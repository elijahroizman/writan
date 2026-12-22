// Builds writan-server, the helper the app installs on a server over SSH (src-tauri/server), for
// Linux on x86_64 and ARM64, into src-tauri/helper. src-tauri/build.rs puts what it finds there
// inside the app. Both are static musl binaries, so they run on any Linux whatever its C library,
// and the crate is pure Rust, so Rust's own linker builds both on any machine.

import { spawnSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { gzipSync } from 'node:zlib'

const app = join(dirname(fileURLToPath(import.meta.url)), '../src-tauri')
const target = join(app, 'target/helper')
const out = join(app, 'helper')

function run(command, args, env = {}) {
  const { status, error } = spawnSync(command, args, { cwd: app, stdio: 'inherit', env: { ...process.env, ...env } })
  if (error) throw error
  if (status !== 0) process.exit(status ?? 1)
}

const triples = { x86_64: 'x86_64-unknown-linux-musl', aarch64: 'aarch64-unknown-linux-musl' }
run('rustup', ['target', 'add', ...Object.values(triples)])
mkdirSync(out, { recursive: true })
for (const [arch, triple] of Object.entries(triples)) {
  run('cargo', ['build', '--release', '--locked', '-p', 'writan-server', '--target', triple], {
    CARGO_TARGET_DIR: target,
    [`CARGO_TARGET_${triple.toUpperCase().replaceAll('-', '_')}_LINKER`]: 'rust-lld',
    // Where it was built doesn't end up in it, so the same source gives the same helper.
    [`CARGO_TARGET_${triple.toUpperCase().replaceAll('-', '_')}_RUSTFLAGS`]: `--remap-path-prefix=${app}=/writan --remap-path-prefix=${process.env.CARGO_HOME ?? join(process.env.HOME ?? '', '.cargo')}=/cargo`,
  })
  const helper = readFileSync(join(target, triple, 'release/writan-server'))
  // The server checks what arrives against this before it runs it.
  const sha256 = createHash('sha256').update(helper).digest('hex')
  const packed = gzipSync(helper, { level: 9 })
  writeFileSync(join(out, `${arch}.gz`), packed)
  writeFileSync(join(out, `${arch}.sha256`), sha256)
  console.log(`${arch}: ${helper.length} bytes, ${packed.length} packed, ${sha256}`)
}
