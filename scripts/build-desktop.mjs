// Use identical Rust and linker options for distributable builds and measurements.
import { execFileSync, spawnSync } from 'node:child_process'
import { resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

export function desktopBuildArgs(args = []) {
  const targetIndex = args.indexOf('--target')
  const target = targetIndex >= 0
    ? args[targetIndex + 1]
    : args.find((arg) => arg.startsWith('--target='))?.slice(9)
      ?? process.env.CARGO_BUILD_TARGET
      ?? execFileSync('rustc', ['-vV'], { encoding: 'utf8' }).match(/^host: (\S+)/m)?.[1]
  const manifest = fileURLToPath(new URL('../desktop/app/Cargo.toml', import.meta.url))
  const options = ['--locked', '--release', '--manifest-path', manifest, '--bin', 'writan', ...args]
  // x86_64 Linux ships with rust-lld. Fold identical functions only when their
  // addresses are insignificant. Let LLVM share repeated machine sequences
  // during final LTO without changing other hosts or third-party build scripts.
  if (target === 'x86_64-unknown-linux-gnu') {
    return ['rustc', ...options, '--', '-Clink-arg=-Wl,--icf=safe', '-Cllvm-args=-enable-machine-outliner=always', '-Cllvm-args=-machine-outliner-reruns=2']
  }
  return ['build', ...options]
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const run = spawnSync('cargo', desktopBuildArgs(process.argv.slice(2)), { stdio: 'inherit' })
  if (run.error) throw run.error
  process.exitCode = run.status ?? 1
}
