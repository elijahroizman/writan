/**
 * The two words that both people see when one joins the other's document, or both computers show when
 * one gets to open the other's files (crates/collab-wasm/src/words.rs). They differ when someone is in
 * between. `note` says what to do with them.
 */
export function JoinWords({ id, words, note }: { id?: string; words: string; note: string }) {
  return (
    <div id={id} className="join-words">
      <strong>{words}</strong>
      <span>{note}</span>
    </div>
  )
}
