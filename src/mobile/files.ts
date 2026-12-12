import { native, request } from "./device";
import { Directory, Filesystem } from "@capacitor/filesystem";
import { kindFromPath } from "../lib/kinds";
import { basename, download } from "../lib/platform";

// Keep paths relative to the app's Documents directory. Its absolute path changes on iOS updates.
const directory = Directory.Documents;
const prefix = "local:/";
function fileName(name: string) {
  if (!name.trim() || /[\\/:\x00-\x1f]/.test(name) || name.startsWith("."))
    throw Error("Choose a valid file name.");
  return name;
}
function local(path: string) {
  if (!path.startsWith(prefix)) throw Error("Choose a file from Writan.");
  return { directory, path: fileName(path.slice(prefix.length)) };
}
function encode(bytes: Uint8Array) {
  const chunks = [];
  for (let i = 0; i < bytes.length; i += 32768)
    chunks.push(String.fromCharCode(...bytes.subarray(i, i + 32768)));
  return btoa(chunks.join(""));
}
async function decode(data: string | Blob) {
  if (typeof data !== "string") return new Uint8Array(await data.arrayBuffer());
  const raw = atob(data);
  const bytes = new Uint8Array(raw.length);
  for (let i = 0; i < raw.length; i++) bytes[i] = raw.charCodeAt(i);
  return bytes;
}
export async function read(path: string) {
  if (native)
    return decode(await request<string>("read", { name: local(path).path }));
  return decode((await Filesystem.readFile(local(path))).data);
}
export async function write(path: string, bytes: Uint8Array) {
  if (native)
    return request("write", { name: local(path).path, data: encode(bytes) });
  await Filesystem.writeFile({ ...local(path), data: encode(bytes) });
}
export async function exists(path: string) {
  if (native)
    return (
      (await request<string>("exists", { name: local(path).path })) === "yes"
    );
  return Filesystem.stat(local(path)).then(
    () => true,
    () => false,
  );
}
export async function list() {
  if (native)
    return (await request<string[]>("list")).map((path) => ({
      path,
      kind: kindFromPath(path)!,
      openedAt: 0,
    }));
  await Filesystem.mkdir({ directory, path: "", recursive: true }).catch(
    () => {},
  );
  const { files } = await Filesystem.readdir({ directory, path: "" });
  return files
    .filter(
      (f) =>
        f.type === "file" && !f.name.startsWith(".") && kindFromPath(f.name),
    )
    .map((f) => ({
      path: prefix + f.name,
      kind: kindFromPath(f.name)!,
      openedAt: f.mtime,
    }))
    .sort((a, b) => b.openedAt - a.openedAt);
}
export async function available(name: string) {
  fileName(name);
  const taken = new Set((await list()).map((f) => f.path.toLowerCase()));
  let path = prefix + name;
  for (let n = 2; taken.has(path.toLowerCase()); n++)
    path = prefix + name.replace(/(\.[^.]+)?$/, " " + n + "$1");
  return path;
}
// Imports are always copies. Serialize multi-file imports, including equal names from two providers.
export async function importFile(name: string, bytes: Uint8Array) {
  if (!kindFromPath(name)) throw Error("Unsupported file type.");
  const path = await available(name);
  await write(path, bytes);
  return { name: basename(path), path, bytes };
}
export async function send(name: string, bytes: Uint8Array) {
  if (!native) return download(name, bytes);
  await request("share", { name: fileName(name), data: encode(bytes) });
}
