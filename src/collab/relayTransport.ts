// iroh represents an absolute DNS name with a final dot. WebKit includes that
// dot when matching TLS certificates, so the relay connection fails. Normalize
// only the hostname at the browser boundary, leaving the port and path intact.
function relayUrl(value: string) {
  const url = new URL(value)
  if (url.hostname.endsWith('.')) url.hostname = url.hostname.slice(0, -1)
  return url.href
}

export function relaySocket(url: string, protocols?: string | string[]) {
  return new WebSocket(relayUrl(url), protocols)
}

export function relayRequest(url: string, options?: RequestInit) {
  return new Request(relayUrl(url), options)
}
