import assert from 'node:assert/strict'
import { test } from 'node:test'

// Node versions without native TypeScript support still run the rest of the suite.
test('WebKit relay connections use the certificate hostname without changing the path or query', { skip: !process.features.typescript }, async (t) => {
  const { relaySocket, relayRequest } = await import('../../src/collab/relayTransport.ts')
  const previous = globalThis.WebSocket
  t.after(() => { globalThis.WebSocket = previous })
  globalThis.WebSocket = class {
    constructor(url, protocols) {
      this.url = url
      this.protocols = protocols
    }
  }
  const socket = relaySocket('wss://relay.example.:8443/relay?name=doc.', ['iroh'])
  assert.equal(socket.url, 'wss://relay.example:8443/relay?name=doc.')
  assert.deepEqual(socket.protocols, ['iroh'])
  assert.equal(relayRequest('https://relay.example./test./ping').url, 'https://relay.example/test./ping')
  assert.equal(relayRequest('https://relay.example/test./ping').url, 'https://relay.example/test./ping')
  assert.equal(relaySocket('wss://[::1]:9999/relay').url, 'wss://[::1]:9999/relay')
})
