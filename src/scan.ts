// Where a scan looks, what it may touch while looking, and the helpers the
// probes share. Each probe measures one family of locations and never
// changes anything; probes run concurrently, one worker thread each, and
// the catch-all runs last with everything they claimed.
import { type Action, type Category, type Item, type Safety } from "./item.ts";
import * as proc from "./proc.ts";
import * as sys from "./sys.ts";

export { MB } from "./sys.ts";

/** What every probe is told about the machine; plain data, so it crosses to workers. */
export interface Env {
  home: string;
  /**
   * Without it, locations macOS guards with a prompt are skipped entirely,
   * so a scan never raises a queue of permission dialogs.
   */
  fullDiskAccess: boolean;
  /** System locations and tools (`/Library`, `simctl`, `docker`, `tmutil`). */
  system: boolean;
  pathDirs: string[];
  /** The selected developer directory, asked once per scan: `xcrun` without tools opens an install dialog. */
  developerDir: string | null;
}

/** `~/Library/Safari` refuses a listing without Full Disk Access instead of prompting. */
export function hasFullDiskAccess(home: string): boolean {
  if (sys.env("SYSDATA_NO_FULL_DISK_ACCESS") !== null) return false;
  return sys.canList(`${home}/Library/Safari`);
}

export function developerDir(): string | null {
  const text = proc.probe("/usr/bin/xcode-select", ["-p"]);
  if (text === null) return null;
  const trimmed = text.trim();
  return trimmed.length > 0 && sys.exists(trimmed) ? trimmed : null;
}

export function makeEnv(system: boolean, home: string = sys.home()): Env {
  return {
    home,
    fullDiskAccess: hasFullDiskAccess(home),
    system,
    pathDirs: proc.searchPath(home),
    developerDir: system ? developerDir() : null,
  };
}

/** A probe's view of the scan. */
export class Scan {
  private readonly simctlCache = new Map<string, string | null>();

  constructor(readonly env: Env) {}

  get home(): string {
    return this.env.home;
  }

  /** A path in the home folder. */
  at(relative: string): string {
    return `${this.env.home}/${relative}`;
  }

  /** Folders macOS asks about one dialog at a time without Full Disk Access. */
  isProtected(path: string): boolean {
    if (this.env.fullDiskAccess) return false;
    for (const rel of [
      "Library/Containers", "Library/Group Containers", "Desktop", "Documents", "Downloads", "Music",
      "Pictures", "Movies",
    ]) {
      if (sys.isWithin(path, `${this.env.home}/${rel}`)) return true;
    }
    return false;
  }

  measure(path: string): sys.Measurement {
    return sys.measure(path);
  }

  /** `xcrun simctl …` as parsed JSON, or null without developer tools. */
  simctl<T>(args: string[]): T | null {
    if (this.env.developerDir === null) return null;
    const key = args.join("\0");
    let text = this.simctlCache.get(key);
    if (text === undefined) {
      text = proc.probe("/usr/bin/xcrun", ["simctl", ...args]);
      this.simctlCache.set(key, text);
    }
    if (text === null) return null;
    try {
      return JSON.parse(text) as T;
    } catch {
      return null;
    }
  }

  which(name: string): string | null {
    return proc.which(name, this.env.pathDirs);
  }

  /**
   * An item for a location on disk, or null when it is missing or under
   * `minBytes`.
   */
  dirItem(
    id: string,
    category: Category,
    name: string,
    detail: string,
    path: string,
    safety: Safety,
    action: Action,
    minBytes = 1,
  ): Item | null {
    if (!sys.exists(path)) return null;
    const m = sys.measure(path);
    if (m.bytes < Math.max(minBytes, 1)) return null;
    return { id, category, name, detail, size: m.bytes, safety, action, reveal: path, modified: m.newest, alsoClaims: [] };
  }
}

/** A complete item with the optional fields defaulted. */
export function item(
  fields: Pick<Item, "id" | "category" | "name" | "detail" | "size" | "safety" | "action"> & Partial<Item>,
): Item {
  return {
    id: fields.id,
    category: fields.category,
    name: fields.name,
    detail: fields.detail,
    size: fields.size,
    safety: fields.safety,
    action: fields.action,
    reveal: fields.reveal ?? null,
    modified: fields.modified ?? null,
    alsoClaims: fields.alsoClaims ?? [],
  };
}

export const nameOf = sys.baseName;

export function stemOf(path: string): string {
  const name = sys.baseName(path);
  const dot = name.lastIndexOf(".");
  return dot > 0 ? name.slice(0, dot) : name;
}

export function extensionIs(path: string, extension: string): boolean {
  const name = sys.baseName(path);
  const dot = name.lastIndexOf(".");
  return dot > 0 && name.slice(dot + 1) === extension;
}

/** `~/…` for paths in the home folder. */
export function abbreviate(path: string, home: string): string {
  if (path === home) return "~";
  if (path.startsWith(home + "/")) return "~" + path.slice(home.length);
  return path;
}

export function trace(name: string, startedMs: number): void {
  if (sys.env("SYSDATA_TRACE") === null) return;
  const elapsed = Math.round(sys.monotonicMs() - startedMs);
  console.error(`${String(elapsed).padStart(8)} ms ${name}`);
}
