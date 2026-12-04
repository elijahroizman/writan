import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

import { checkPr } from '../../scripts/check-pr.mjs';

const root = fileURLToPath(new URL('../..', import.meta.url));
const script = join(root, 'scripts/check-pr.mjs');
const template = readFileSync(join(root, '.github/pull_request_template.md'), 'utf8');

// The template with each section filled in the way it asks.
const filled = template
  .replace(/## What changed\n\n(<!--[\s\S]*?-->)\n\n-/, '## What changed\n\n$1\n\n- Keep column widths when a sheet is renamed.')
  .replace(/## Screenshots\n\n(<!--[\s\S]*?-->)/, '## Screenshots\n\n$1\n\nNo visible change.')
  .replace(/## Evidence\n\n(<!--[\s\S]*?-->)\n\n-/, '## Evidence\n\n$1\n\n- `cargo test -p office-sheets`: 182 passed.')
  .replace(/## Known limitations\n\n(<!--[\s\S]*?-->)\n\n-/, '## Known limitations\n\n$1\n\n- None known.');
const title = 'fix(excel): keep column widths when a sheet is renamed';
// Replaces the filled-in text, not the same words in a template comment.
const swap = (from, to) => {
  const i = filled.lastIndexOf(from);
  return filled.slice(0, i) + to + filled.slice(i + from.length);
};
const withModel = (line) => `${filled.trimEnd()}\n\n${line}\n`;

const problems = (body, t = title, extra = {}) => checkPr({ title: t, body, ...extra }).problems;
const failsWith = (body, re, t) => {
  const p = problems(body, t);
  assert.ok(p.some((m) => re.test(m)), `expected a problem matching ${re}, got ${JSON.stringify(p)}`);
};

test('a description filled in from the template passes, with or without a model line', () => {
  assert.deepEqual(problems(filled), []);
  assert.deepEqual(problems(withModel('Created with Claude Opus 5.5 in Claude Code.')), []);
});

test('the unfilled template fails on every section', () => {
  const p = problems(template);
  assert.equal(p.length, 4, JSON.stringify(p));
});

test('titles', () => {
  for (const ok of ['fix: x', 'feat(pdf)!: drop the old format', 'chore(release): 1.0.0', 'ci(a-1): y']) {
    assert.deepEqual(problems(filled, ok), [], ok);
  }
  for (const bad of ['Fix: x', 'fix:x', 'fix: ', 'feature: x', 'fix(Excel): x', 'fix(-a): x', 'fix (a): x']) {
    failsWith(filled, /The title must be `type\(scope\): summary`/, bad);
  }
});

test('release pull requests skip the description', () => {
  assert.deepEqual(problems('', 'chore(release): 1.2.3'), []);
});

test('only a version title counts as a release', () => {
  assert.ok(problems('', 'chore(release): tidy notes').length > 0);
  assert.ok(problems('', 'chore(release): 1.2.3-.').length > 0);
  assert.deepEqual(problems('', 'chore(release): 1.2.3-beta.1'), []);
});

test('the attribution line does not fill the last section, and a fenced example is not the model line', () => {
  failsWith(swap('- None known.', '-') + '\n\nCreated with Claude Opus 5.5 in Claude Code.', /"## Known limitations" is empty/);
  const fenced = filled.replace('## Evidence', '## Evidence\n\n```\nCreated with Grok 4.7 in Grok build.\n```');
  assert.deepEqual(problems(fenced), []);
});

test('sections must exist and be filled in', () => {
  failsWith(filled.replace('## Evidence', '## Proof'), /no "## Evidence" section/);
  failsWith(swap('- None known.', '-'), /"## Known limitations" is empty/);
  failsWith(swap('No visible change.', ''), /"## Screenshots" is empty/);
});

test('screenshots need an image or "No visible change."', () => {
  failsWith(swap('No visible change.', 'Looks better.'), /"## Screenshots" has no image/);
  assert.deepEqual(problems(swap('No visible change.', '![after](https://x/a.png)')), []);
  assert.deepEqual(problems(swap('No visible change.', '<img src="https://x/a.png" width="400">')), []);
  // Seven of nine agents in the ablation wrote this for a change that added a menu item.
  failsWith(swap('No visible change.', 'No visible change beyond one new menu item and palette entry.'), /"## Screenshots" has no image/);
  assert.deepEqual(problems(swap('No visible change.', 'No visible change')), []);
  assert.deepEqual(problems(swap('No visible change.', '**No visible change.**')), []);
});

test('evidence needs a command', () => {
  failsWith(swap('`cargo test -p office-sheets`: 182 passed.', 'Tests pass.'), /"## Evidence" names no command/);
  assert.deepEqual(problems(swap('- `cargo test -p office-sheets`: 182 passed.', '```\nnpm test\n```')), []);
});

test('model lines', () => {
  for (const ok of [
    'Created with Claude Fable 5.2 in Claude Code.',
    'Created with Claude Sonnet 5.5 in Claude Code.',
    'Created with GPT-6.2 Sol in Codex.',
    'Created with GPT-6.2 Astra in Codex.',
    'Created with SWE-2.1 in Devin.',
    'Created with Muse Wonder Full in Muse.',
    'Created with Claude Opus 5.5 and Gemini 4 Neon in Claude Code.',
    'Created with Claude Opus 5.5, Gemini 4 Neon in T3 Code.',
    'Created with Gemini 4 Neon in Antigravity and Claude Opus 5.5 in Claude Code. Reviewed with GPT-6.2 Sol in Codex.',
    'Created with Gemini 4 Neon in T3 Code (with Claude Opus 5.5 in Claude Code and review by Grok 4.7 in Grok build).',
    'Created with Claude Opus 5.5 in Claude Code.\nReviewed with Grok 4.7 in Grok build.\n\n🤖 Generated with [Claude Code](https://claude.com/claude-code)',
  ]) {
    assert.deepEqual(problems(withModel(ok)), [], ok);
  }
  failsWith(withModel('Created with Opus in Claude Code.'), /"Opus" isn't a full model name.*"Claude Opus 5.5"/);
  failsWith(withModel('Created with Sol 6.2 in Codex.'), /"Sol 6.2" isn't a full model name.*"GPT-6.2 Sol"/);
  failsWith(withModel('Created with Grok 4.7 in Grok build.'), /^Grok 4.7 may not open pull requests; hand the change/);
  failsWith(withModel('Created with Muse Spark in Muse.'), /^Muse Spark may not open pull requests/);
  failsWith(withModel('Created with Gemini 4 Neon orchestrator in Devin.'), /Neon orchestrator may not open pull requests/);
  failsWith(withModel('Created with Orchestrator (Neon) in Devin.'), /Orchestrator \(Neon\) may not open pull requests/);
  // Only the first model opened the pull request; models credited after it may be any model.
  assert.deepEqual(problems(withModel('Created with Claude Opus 5.5 and Grok 4.7 in T3 Code.')), []);
  failsWith(withModel('Created with Grok 4.7 and Claude Opus 5.5 in T3 Code.'), /^Grok 4.7 may not/);
  assert.deepEqual(problems(withModel('Created with Claude Opus 5.5 in Claude Code and Gemini 4 Neon orchestrator in Antigravity.')), []);
  assert.deepEqual(problems(withModel('Created with Claude Opus 5.5 and Gemini 4 Neon orchestrator in T3 Code.')), []);
  // An example in an HTML comment is not the description's own line.
  assert.deepEqual(problems(`${filled}\n<!-- Created with Grok 4.7 in Grok build. -->\n`), []);
  failsWith(withModel('Created with Claude Code.'), /doesn't name a model and harness/);
  failsWith(withModel('Created with Claude Opus 5.5 in Claude Code'), /doesn't name a model and harness/);
});

function repo(commits) {
  const dir = mkdtempSync(join(tmpdir(), 'check-pr-'));
  const git = (...args) => execFileSync('git', args, { cwd: dir, encoding: 'utf8' });
  git('init', '-q', '-b', 'main');
  git('config', 'user.email', 'a@example.com');
  git('config', 'user.name', 'A Person');
  git('commit', '-q', '--allow-empty', '-m', 'base');
  for (const message of commits) git('commit', '-q', '--allow-empty', '-m', message);
  return dir;
}

function run(dir, body, range = 'HEAD~2..HEAD') {
  const pr = join(dir, 'PR.md');
  writeFileSync(pr, `${title}\n\n${body}`);
  return spawnSync(process.execPath, [script, pr, '--commits', range], {
    cwd: dir,
    encoding: 'utf8',
    env: { ...process.env, GITHUB_ACTIONS: '' },
  });
}

const trailer = '\n\nCo-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>';

test('--commits: a model PR needs a Co-Authored-By trailer on each commit', (t) => {
  const dir = repo([`one${trailer}`, 'two']);
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const r = run(dir, withModel('Created with Claude Opus 5.5 in Claude Code.'));
  assert.equal(r.status, 1, r.stdout);
  assert.match(r.stdout, /Commit [0-9a-f]{10} has no Co-Authored-By trailer/);
  assert.equal(r.stdout.match(/has no Co-Authored-By/g).length, 1);
});

test('--commits: a person as co-author does not stand in for the model', (t) => {
  const dir = repo([`one${trailer}`, 'two\n\nCo-Authored-By: Ada Lovelace <ada@example.com>']);
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const r = run(dir, withModel('Created with Claude Opus 5.5 in Claude Code.'));
  assert.equal(r.status, 1, r.stdout);
  assert.match(r.stdout, /no Co-Authored-By trailer naming a model/);
});

test('--commits: an attribution example in an HTML comment is not a model line', (t) => {
  const dir = repo(['one', 'two']);
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const r = run(dir, `${filled}\n<!--\nCreated with Claude Opus 5.5 in Claude Code.\n-->\n`);
  assert.equal(r.status, 0, r.stdout);
});

test('--commits: model co-authors need a model line', (t) => {
  const dir = repo([`one${trailer}`, `two${trailer}`]);
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const r = run(dir, filled);
  assert.equal(r.status, 1, r.stdout);
  assert.match(r.stdout, /Commits name Claude Opus 5.5 as co-author; end the description with `Created with <model> in <harness>.`/);
  const ok = run(dir, withModel('Created with Claude Opus 5.5 in Claude Code.'));
  assert.equal(ok.status, 0, ok.stdout);
  assert.match(ok.stdout, /OK: commits: 2 checked/);
});

test('--commits: a person with a person co-author passes', (t) => {
  const dir = repo(['one\n\nCo-Authored-By: B Person <b@example.com>', 'two']);
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const r = run(dir, filled);
  assert.equal(r.status, 0, r.stdout);
});

test('CLI reads TITLE and BODY, prints ::error:: in GitHub Actions and exits 1', () => {
  const env = { ...process.env, TITLE: 'Fix stuff', BODY: filled, GITHUB_ACTIONS: 'true' };
  const r = spawnSync(process.execPath, [script], { encoding: 'utf8', env });
  assert.equal(r.status, 1);
  assert.match(r.stdout, /^::error::The title must be/m);
  const titleOnly = spawnSync(process.execPath, [script, '--title'], { encoding: 'utf8', env: { ...env, TITLE: title, BODY: '' } });
  assert.equal(titleOnly.status, 0, titleOnly.stdout);
  assert.match(titleOnly.stdout, /^OK: title: /m);
});
