// Stands in for crates/collab-wasm in builds other than the web build, which never load it
// (vite.config.ts aliases `virtual:collab-wasm` here).

export default async function init(): Promise<void> {
  throw new Error('Joining from a browser needs Writan’s web build.')
}

export function join(): Promise<never> {
  throw new Error('Joining from a browser needs Writan’s web build.')
}
