/**
 * The two words that the person sharing and the person joining both see (crates/collab-wasm/src/words.rs).
 * They differ when someone is in between. `name` is who else sees them.
 */
export function JoinWords({ id, words, name }: { id?: string; words: string; name: string }) {
  return (
    <div id={id} className="join-words">
      <strong>{words}</strong>
      <span>Check that {name} sees the same words.</span>
    </div>
  )
}
