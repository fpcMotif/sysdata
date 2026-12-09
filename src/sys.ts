// Typed wrappers over the native calls in ts. Paths are plain strings;
// sizes and times are numbers (seconds since the epoch), exact well past
// any disk's size.
import {
  sdCanList,
  sdChildren,
  sdConfstr,
  sdDevice,
  sdDirSizes,
  sdDiskSpace,
  sdExecutablePath,
  sdIsFlagProtected,
  sdKind,
  sdKnownClear,
  sdLastNewest,
  sdMakePath,
  sdMakeTempDir,
  sdMeasure,
  sdMemInfo,
  sdMode,
  sdMonotonicMs,
  sdMtime,
  sdNeedsRoot,
  sdNow,
  sdPlist,
  sdPrepare,
  sdProjectModified,
  sdPublishFile,
  sdReadFile,
  sdRealpath,
  sdRemoveTree,
  sdReveal,
  sdRmdir,
  sdShallowModified,
  sdSubdirectories,
  sdSymlink,
  sdTrash,
  sdUnlink,
} from "./ffi.ts";

export const MB = 1_048_576;

export interface Measurement {
  bytes: number;
  /** Newest regular-file modification; null when nothing was counted. */
  newest: number | null;
}

export type Kind = "file" | "dir" | "other";

export interface Child {
  path: string;
  kind: Kind;
  modified: number;
}

export function prepare(): void {
  sdPrepare();
}

/** Allocated bytes under `path`, remembered for the catch-all. */
export function measure(path: string): Measurement {
  const bytes = sdMeasure(path, -1, true);
  const newest = sdLastNewest();
  return { bytes, newest: newest < 0 ? null : newest };
}

/** Like `measure`, counting only files modified at or before `cutoff`. */
export function measureOlderThan(path: string, cutoff: number): Measurement {
  const bytes = sdMeasure(path, Math.max(0, cutoff), false);
  const newest = sdLastNewest();
  return { bytes, newest: newest < 0 ? null : newest };
}

export function forgetMeasured(): void {
  sdKnownClear();
}

/** Totals of every directory under `root` to `maxDepth`, never entering `skip`. */
export function directorySizes(root: string, maxDepth: number, skip: string[]): Map<string, number> {
  const out = new Map<string, number>();
  sdDirSizes(root, maxDepth, skip.join("\0"), (path: string, bytes: number) => {
    out.set(path, bytes);
  });
  return out;
}

const kinds: Kind[] = ["file", "dir", "other"];

/** Direct children, hidden ones included, sorted by path. */
export function children(dir: string): Child[] {
  const out: Child[] = [];
  sdChildren(dir, (path: string, kind: number, modified: number) => {
    out.push({ path, kind: kinds[kind] ?? "other", modified });
  });
  return out;
}

/** The folder opens for listing. */
export function canList(dir: string): boolean {
  return sdCanList(dir);
}

export function subdirectories(dir: string): string[] {
  const out: string[] = [];
  sdSubdirectories(dir, (path: string) => {
    out.push(path);
  });
  return out;
}

export function projectModified(dir: string): number | null {
  const t = sdProjectModified(dir);
  return t < 0 ? null : t;
}

export function shallowModified(dir: string): number | null {
  const t = sdShallowModified(dir);
  return t < 0 ? null : t;
}

export function exists(path: string): boolean {
  return sdKind(path, true) >= 0;
}

/** Exists without following a final symlink (a dangling link counts). */
export function lexists(path: string): boolean {
  return sdKind(path, false) >= 0;
}

export function isDir(path: string): boolean {
  return sdKind(path, true) === 1;
}

export function isFile(path: string): boolean {
  return sdKind(path, true) === 0;
}

export function isSymlink(path: string): boolean {
  return sdKind(path, false) === 2;
}

/** lstat's mode, null when missing. */
export function mode(path: string): number | null {
  const m = sdMode(path);
  return m < 0 ? null : m;
}

export function deviceOf(path: string, follow = false): number | null {
  const d = sdDevice(path, follow);
  return d < 0 ? null : d;
}

export function mtime(path: string): number | null {
  const t = sdMtime(path);
  return t < 0 ? null : t;
}

/** File flags macOS uses to protect data even from root. */
export function isFlagProtected(path: string): boolean {
  return sdIsFlagProtected(path);
}

/** Exists, and this user cannot unlink it from its parent. */
export function needsRoot(path: string): boolean {
  return sdNeedsRoot(path);
}

/** Whether `path` lives on the startup volume. Unknown counts as yes. */
export function onBootVolume(path: string): boolean {
  const root = deviceOf("/", true);
  const dev = deviceOf(path, true);
  if (root === null || dev === null || root === dev) return true;
  const data = deviceOf("/System/Volumes/Data", true);
  return data === null || data === dev;
}

function text(fill: (cb: (s: string) => void) => void): string | null {
  let out: string | null = null;
  fill((s: string) => {
    out = s;
  });
  return out;
}

export function realpath(path: string): string | null {
  return text((cb) => sdRealpath(path, cb));
}

export const CS_DARWIN_USER_DIR = 65536;
export const CS_DARWIN_USER_TEMP_DIR = 65537;
export const CS_DARWIN_USER_CACHE_DIR = 65538;

/** `getconf DARWIN_USER_CACHE_DIR` and friends, without the trailing slash. */
export function confstrPath(name: number): string | null {
  const s = text((cb) => sdConfstr(name, cb));
  if (s === null) return null;
  return s.length > 1 && s.endsWith("/") ? s.slice(0, -1) : s;
}

export function executablePath(): string | null {
  return text((cb) => sdExecutablePath(cb));
}

/** The whole file, null when missing or larger than `limit`. */
export function readFile(path: string, limit = 16 * MB): string | null {
  return text((cb) => sdReadFile(path, limit, cb));
}

/** errno, 0 on success. */
export function unlink(path: string): number {
  return sdUnlink(path);
}

export function rmdir(path: string): number {
  return sdRmdir(path);
}

/** Deletes a tree without following any symlink. errno, 0 on success. */
export function removeTree(path: string): number {
  return sdRemoveTree(path);
}

export function makePath(path: string): number {
  return sdMakePath(path);
}

/** Atomic replace: readers see the old file or the whole new one. */
export function publishFile(path: string, data: string): number {
  return sdPublishFile(path, data);
}

export function symlink(target: string, link: string): number {
  return sdSymlink(target, link);
}

export function makeTempDir(): string | null {
  return text((cb) => sdMakeTempDir(cb));
}

export function now(): number {
  return sdNow();
}

export function monotonicMs(): number {
  return sdMonotonicMs();
}

export interface MemInfo {
  footprint: number;
  peak: number;
  rss: number;
}

export function memInfo(): MemInfo {
  const out: MemInfo = { footprint: 0, peak: 0, rss: 0 };
  sdMemInfo((footprint: number, peak: number, rss: number) => {
    out.footprint = footprint;
    out.peak = peak;
    out.rss = rss;
  });
  return out;
}

export function trash(path: string): boolean {
  return sdTrash(path) === 0;
}

export function reveal(path: string): void {
  sdReveal(path);
}

export interface DiskSpace {
  free: number;
  capacity: number;
  /** What macOS could give back if something important needed room. */
  purgeable: number;
}

export function diskSpace(): DiskSpace {
  const out: DiskSpace = { free: 0, capacity: 0, purgeable: 0 };
  sdDiskSpace((free: number, capacity: number, purgeable: number) => {
    out.free = free;
    out.capacity = capacity;
    out.purgeable = purgeable;
  });
  return out;
}

export type PlistValue =
  | { kind: "text"; text: string }
  | { kind: "date"; seconds: number }
  | { kind: "number"; value: number }
  | { kind: "bool"; value: boolean };

/** Top-level values of a property list, XML or binary. */
export function plistValues(path: string, keys: string[]): Map<string, PlistValue> {
  const out = new Map<string, PlistValue>();
  sdPlist(path, keys.join("\0"), (key: string, kind: number, t: string, n: number) => {
    if (kind === 1) out.set(key, { kind: "text", text: t });
    else if (kind === 2) out.set(key, { kind: "date", seconds: Math.max(0, Math.floor(n)) });
    else if (kind === 3) out.set(key, { kind: "number", value: n });
    else if (kind === 4) out.set(key, { kind: "bool", value: n !== 0 });
  });
  return out;
}

export function plistString(path: string, key: string): string | null {
  const v = plistValues(path, [key]).get(key);
  return v !== undefined && v.kind === "text" ? v.text : null;
}

export function env(name: string): string | null {
  const v = process.env[name];
  return v === undefined ? null : v;
}

export function home(): string {
  return env("HOME") ?? "/";
}

// ------------------------------------------------------------------ paths

export function baseName(path: string): string {
  const at = path.lastIndexOf("/");
  return at < 0 ? path : path.slice(at + 1);
}

/** The parent, or null for "/" and relative names. */
export function dirName(path: string): string | null {
  const at = path.lastIndexOf("/");
  if (at < 0 || path === "/") return null;
  return at === 0 ? "/" : path.slice(0, at);
}

export function join(...parts: string[]): string {
  let out = "";
  for (const p of parts) {
    if (p.length === 0) continue;
    if (out.length === 0 || p.startsWith("/")) out = out.length === 0 ? p : out.endsWith("/") ? out + p.slice(1) : out + p;
    else out = out.endsWith("/") ? out + p : out + "/" + p;
  }
  return out;
}

/** `path` is `base` or lies inside it. */
export function isWithin(path: string, base: string): boolean {
  if (path === base) return true;
  return path.length > base.length && path.startsWith(base) && (base.endsWith("/") || path.startsWith("/", base.length));
}
