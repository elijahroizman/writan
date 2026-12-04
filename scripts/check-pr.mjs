#!/usr/bin/env node
// Checks a pull request before it's opened and again in CI (.github/workflows/pr-checks.yml).
// Title: Conventional Commits, `type(scope)!: summary`. Description: the four template sections, each filled in, with a
// screenshot or "No visible change." and at least one command in backticks under Evidence. A model that made the change
// ends the description with `Created with <model> in <harness>.`, naming itself by its full public name, and only the
// models in ALLOWED_MODELS may open a pull request. With --commits, each commit of a model's PR has a Co-Authored-By trailer.
//
// Usage: node scripts/check-pr.mjs PR.md     (first line the title, then a blank line, then the description)
//        TITLE=… BODY=… node scripts/check-pr.mjs [--title | --body] [--commits <base>..<head>]

import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { pathToFileURL } from 'node:url';

// The only models that may open a pull request: the nickname, the full public name it must be written as, and an example.
export const ALLOWED_MODELS = [
  { name: 'Opus', full: /^Claude Opus \d+(\.\d+)*$/, example: 'Claude Opus 5.5' },
  { name: 'Fable', full: /^Claude Fable \d+(\.\d+)*$/, example: 'Claude Fable 5.2' },
  { name: 'Sonnet', full: /^Claude Sonnet \d+(\.\d+)*$/, example: 'Claude Sonnet 5.5' },
  { name: 'Sol', full: /^GPT-\d+(\.\d+)* Sol$/, example: 'GPT-6.2 Sol' },
  { name: 'Astra', full: /^GPT-\d+(\.\d+)* Astra$/, example: 'GPT-6.2 Astra' },
  { name: 'Muse Wonder Full', full: /^Muse Wonder Full$/, example: 'Muse Wonder Full' },
  { name: 'SWE', full: /^SWE-\d+(\.\d+)*$/, example: 'SWE-2.1' },
  { name: 'Neon', full: /^Gemini \d+(\.\d+)* Neon$/, example: 'Gemini 4 Neon' }, // plain Neon only, not Neon orchestrator
];

const TYPES = ['feat', 'fix', 'perf', 'refactor', 'docs', 'test', 'build', 'ci', 'chore', 'revert', 'style'];
const TITLE_RE = new RegExp(`^(${TYPES.join('|')})(\\([a-z0-9][a-z0-9-]*\\))?!?: \\S.*$`, 's');
const SECTIONS = ['What changed', 'Screenshots', 'Evidence', 'Known limitations'];
const MODEL_LINE_HELP = 'end the description with `Created with <model> in <harness>.`';
// A Co-Authored-By trailer that names a model rather than a person.
const MODEL_COAUTHOR_RE = /noreply@anthropic\.com|\b(Claude|GPT|Gemini|SWE|Grok|Muse|Codex|Copilot|Devin|Cursor)\b/i;

export function checkTitle(title) {
  if (TITLE_RE.test(title)) return [];
  return [
    `The title must be \`type(scope): summary\`, like \`fix(excel): keep merged cells on paste\`, with type one of ${TYPES.join(', ')}. It is: ${title}`,
  ];
}

// Splits the description into `## ` sections, ignoring headings inside fenced code.
function sections(body) {
  const out = new Map();
  let current = null;
  let fence = false;
  for (const line of body.split(/\r?\n/)) {
    if (/^\s*(```|~~~)/.test(line)) fence = !fence;
    const heading = !fence && /^##\s+(.+?)\s*#*\s*$/.exec(line);
    if (heading) {
      current = heading[1].trim().toLowerCase();
      if (!out.has(current)) out.set(current, []);
    } else if (current) {
      out.get(current).push(line);
    }
  }
  return out;
}

const stripComments = (text) => text.replace(/<!--[\s\S]*?(-->|$)/g, '');
const isFilled = (text) => text.split('\n').some((line) => !/^\s*([-*+]\s*)?$/.test(line));

// The models a `Created with …` sentence names. Parentheses and "and"/commas separate clauses; each clause is
// `<model>` or `<model> in <harness>`. A clause about review ("review by GPT-6.2 Sol in Codex") names a reviewer.
export function modelsIn(sentence) {
  const clauses = sentence
    .replace(/[()]/g, ',')
    .split(/\s*[,;]\s*|\s+and\s+/)
    .map((c) => c.trim().replace(/^(with|by)\s+/i, ''))
    .filter(Boolean);
  if (!clauses.some((c) => / in /.test(c))) return null;
  return clauses.filter((c) => !/^review/i.test(c)).map((c) => c.split(' in ')[0].trim());
}

export function checkModel(model) {
  if (/orchestrator/i.test(model)) {
    return `${model} may not open pull requests; hand the change to the maintainer instead.`;
  }
  if (ALLOWED_MODELS.some((m) => m.full.test(model))) return null;
  const nick = ALLOWED_MODELS.find((m) => new RegExp(`\\b${m.name}\\b`, 'i').test(model));
  if (nick) return `"${model}" isn't a full model name. Write the name your harness reports, like "${nick.example}".`;
  return `${model} may not open pull requests; hand the change to the maintainer instead.`;
}

// The `Created with …` sentence, or null when the description has none (a person wrote it).
export function modelLine(body) {
  let fence = false;
  const line = body.split(/\r?\n/).find((l) => {
    if (/^\s*(```|~~~)/.test(l)) fence = !fence;
    return !fence && /^\s*Created with\b/i.test(l);
  });
  if (line === undefined) return null;
  const m = /^\s*Created with (.+?)\.(?:\s|$)/i.exec(line);
  return { line: line.trim(), sentence: m ? m[1] : null };
}

export function checkBody(body) {
  const problems = [];
  // Attribution lines close the description; they aren't the last section's content.
  const ATTRIBUTION = /^\s*(Created with|Reviewed with|🤖 Generated with)\b/i;
  const found = sections(stripComments(body).split(/\r?\n/).filter((l) => !ATTRIBUTION.test(l)).join('\n'));
  for (const name of SECTIONS) {
    const lines = found.get(name.toLowerCase());
    if (!lines) {
      problems.push(`The description has no "## ${name}" section. Start from .github/pull_request_template.md.`);
      continue;
    }
    const text = lines.join('\n');
    if (!isFilled(text)) {
      problems.push(`"## ${name}" is empty. Fill it in, as the comment in the template says.`);
      continue;
    }
    // "No visible change." must be the whole section: "No visible change beyond a new menu item" is a visible change.
    const noChange = /^\s*(?:[-*+]\s*)?([*_]{0,2})No visible change\.?\1\s*$/i.test(text.trim());
    if (name === 'Screenshots' && !/!\[[^\]]*\]\([^)]+\)|<img\b/i.test(text) && !noChange) {
      problems.push('"## Screenshots" has no image. Add before and after screenshots, or, only if nothing on screen changed, write just "No visible change."');
    }
    if (name === 'Evidence' && !/`[^`\n]+`/.test(text) && !/^\s*(```|~~~)/m.test(text)) {
      problems.push('"## Evidence" names no command. Put each command you ran in backticks, with what it printed.');
    }
  }
  const ml = modelLine(stripComments(body));
  if (ml) {
    const models = ml.sentence && modelsIn(ml.sentence);
    // The opener is what comes before the first " in "; a later orchestrator credit is fine.
    const opener = ml.sentence?.split(/ in |,| and /)[0] ?? '';
    if (/orchestrator/i.test(opener)) {
      problems.push(checkModel(opener));
    } else if (!models || models.length === 0) {
      problems.push(`"${ml.line}" doesn't name a model and harness; ${MODEL_LINE_HELP}`);
    } else {
      // The first model opened the pull request and must be on the list; later ones are credited helpers.
      const problem = checkModel(models[0]);
      if (problem) problems.push(problem);
    }
  }
  return problems;
}

// Each non-merge commit in the range, with its Co-Authored-By trailer values.
export function commitTrailers(range, cwd) {
  const out = execFileSync(
    'git',
    ['log', '--no-merges', '--format=%H%x00%(trailers:key=Co-Authored-By,valueonly)%x00', range],
    { cwd, encoding: 'utf8' },
  );
  const parts = out.split('\0');
  const commits = [];
  for (let i = 0; i + 1 < parts.length; i += 2) {
    const values = parts[i + 1].split('\n').map((v) => v.trim()).filter(Boolean);
    commits.push({ hash: parts[i].trim(), coauthors: values });
  }
  return commits;
}

export function checkCommits(commits, hasModelLine) {
  const problems = [];
  if (hasModelLine) {
    for (const c of commits) {
      if (!c.coauthors.some((v) => MODEL_COAUTHOR_RE.test(v))) {
        problems.push(`Commit ${c.hash.slice(0, 10)} has no Co-Authored-By trailer naming a model. Add one for the model that wrote it.`);
      }
    }
  } else {
    const named = new Set(commits.flatMap((c) => c.coauthors).filter((v) => MODEL_COAUTHOR_RE.test(v)));
    for (const value of named) {
      const who = value.replace(/\s*<[^>]*>\s*$/, '');
      problems.push(`Commits name ${who} as co-author; ${MODEL_LINE_HELP}`);
    }
  }
  return problems;
}

// Returns { ok, problems, notes } for one pull request.
export function checkPr({ title, body, only, commits }) {
  const problems = [];
  const notes = [];
  if (only !== 'body') {
    const p = checkTitle(title);
    problems.push(...p);
    if (!p.length) notes.push(`title: ${title}`);
  }
  if (only !== 'title') {
    if (/^chore\(release\): v?\d+\.\d+\.\d+(-[0-9A-Za-z]+(\.[0-9A-Za-z]+)*)?$/.test(title)) {
      notes.push('description: release pull request, not checked');
    } else {
      const p = checkBody(body);
      problems.push(...p);
      if (!p.length) notes.push('description');
      if (commits) {
        const c = checkCommits(commits, modelLine(stripComments(body)) !== null);
        problems.push(...c);
        if (!c.length) notes.push(`commits: ${commits.length} checked`);
      }
    }
  }
  return { ok: problems.length === 0, problems, notes };
}

function main(argv) {
  const args = argv.slice(2);
  let only = null;
  let range = null;
  let file = null;
  for (let i = 0; i < args.length; i++) {
    if (args[i] === '--title') only = 'title';
    else if (args[i] === '--body') only = 'body';
    else if (args[i] === '--commits') range = args[++i];
    else file = args[i];
  }
  let title = process.env.TITLE ?? '';
  let body = process.env.BODY ?? '';
  if (file) {
    const text = readFileSync(file, 'utf8');
    const nl = text.indexOf('\n');
    title = (nl < 0 ? text : text.slice(0, nl)).trim();
    body = nl < 0 ? '' : text.slice(nl + 1);
  }
  let commits = null;
  if (range) {
    try {
      commits = commitTrailers(range);
    } catch {
      console.log(`Can't read the commits in ${range}. Fetch the base branch, then run this again.`);
      return 1;
    }
  }
  const { ok, problems, notes } = checkPr({ title: title.trim(), body, only, commits });
  const prefix = process.env.GITHUB_ACTIONS === 'true' ? '::error::' : '';
  for (const n of notes) console.log(`OK: ${n}`);
  for (const p of problems) console.log(`${prefix}${p}`);
  return ok ? 0 : 1;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) process.exit(main(process.argv));
