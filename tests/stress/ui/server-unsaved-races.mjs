// The other half of server-unsaved.mjs: its parts about keys, and about edits that are saved, moved or
// discarded while they're being stored.
process.argv.push('--races')
await import('./server-unsaved.mjs')
