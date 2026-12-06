/** The version in package.json (vite.config.ts `define`). */
declare const __APP_VERSION__: string

/** crates/collab-wasm in the web build, a stub elsewhere (vite.config.ts). */
declare module 'virtual:collab-wasm' {
  export interface Guest {
    readonly token: string
    readonly seat: string
    send(text: string): boolean
    close(): void
    free(): void
  }
  export default function init(): Promise<unknown>
  export function join(
    entry: string,
    name: string,
    seat: string | null,
    resume: boolean,
    waiting: () => void,
    onMessage: (frame: string | Uint8Array) => void,
    onClosed: (reason: string) => void,
  ): Promise<Guest>
}

/** WebApp in the web build, desktop App elsewhere (vite.config.ts). */
declare module 'virtual:app-shell' {
  import type { ComponentType } from 'react'
  const Root: ComponentType
  export default Root
}
