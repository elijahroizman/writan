import assert from 'node:assert/strict'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'
import { extractTexInstallerUrls, readTexInstallerUrls } from '../../scripts/check-tex-urls.mjs'

const root = fileURLToPath(new URL('../..', import.meta.url))

test('extracts the pinned MiKTeX and MacTeX URLs from tex.rs', () => {
  assert.deepEqual(readTexInstallerUrls(root), [
    {
      id: 'miktex',
      label: 'MiKTeX installer',
      url: 'https://mirror.ctan.org/systems/win32/miktex/setup/windows-x64/basic-miktex-25.12-x64.exe',
    },
    {
      id: 'mactex',
      label: 'MacTeX installer',
      url: 'https://mirror.ctan.org/systems/mac/mactex/MacTeX.pkg',
    },
  ])
})

test('tracks changed installer names without duplicating them in the script', () => {
  const source = `
const MIKTEX: (&str, &str) = (
    "basic-miktex-26.1-x64.exe",
    "checksum",
);
let url = format!("https://mirror.ctan.org/systems/win32/miktex/setup/windows-x64/{name}");
let name = match variant {
    "basictex" => "BasicTeX.pkg",
    _ => "MacTeX.pkg",
};
download_to(
    &format!("https://mirror.ctan.org/systems/mac/mactex/{name}"),
    &pkg,
)?;
`
  assert.deepEqual(extractTexInstallerUrls(source).map((item) => item.url), [
    'https://mirror.ctan.org/systems/win32/miktex/setup/windows-x64/basic-miktex-26.1-x64.exe',
    'https://mirror.ctan.org/systems/mac/mactex/MacTeX.pkg',
  ])
})

test('rejects source where an installer pattern is missing or ambiguous', () => {
  assert.throws(() => extractTexInstallerUrls(''), /0 matches for the pinned MiKTeX installer name/)
  const source = `
const MIKTEX: (&str, &str) = ("one.exe", "checksum");
const MIKTEX: (&str, &str) = ("two.exe", "checksum");
`
  assert.throws(() => extractTexInstallerUrls(source), /2 matches for the pinned MiKTeX installer name/)
})
