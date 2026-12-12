interface Handler {
  postMessage(message: Record<string, unknown>): Promise<unknown>;
}

const handler = (
  window as Window & { webkit?: { messageHandlers?: { writan?: Handler } } }
).webkit?.messageHandlers?.writan;
export const native = !!handler;

export async function request<T = void>(
  event: string,
  data: Record<string, unknown> = {},
): Promise<T> {
  if (!handler) throw Error("This command requires Writan on iPhone.");
  return (await handler.postMessage({ ...data, event })) as T;
}

export const nativeSpelling = native
  ? {
      check: async (words: string[]) =>
        (await request<{ words: string[] }>("check", { words })).words,
      suggest: async (word: string) =>
        (await request<{ words: string[] }>("suggest", { word })).words,
      learn: (word: string) => request("learn", { word }),
    }
  : null;

export async function pairingKey() {
  const { key } = await request<{ key: string }>("pairingKey");
  return Uint8Array.from(atob(key), (c) => c.charCodeAt(0));
}
