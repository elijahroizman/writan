#!/usr/bin/env node
// Runs every tests/repo/*.test.mjs. Lists the files itself so it works where the shell doesn't expand globs
// (npm's cmd.exe on Windows) and on Node versions whose test runner doesn't either.
import { spawnSync } from 'node:child_process'
import { readdirSync } from 'node:fs'
import { join } from 'node:path'

const dir = join(import.meta.dirname, '../tests/repo')
const files = readdirSync(dir).filter((f) => f.endsWith('.test.mjs')).sort().map((f) => join(dir, f))
process.exit(spawnSync(process.execPath, ['--test', ...files], { stdio: 'inherit' }).status ?? 1)
