// What a scan finds: one row per reclaimable (or explainable) location.
import { needsRoot } from "./sys.ts";

export const categories = [
  "snapshots", "simulators", "runtimes", "xcode", "packages", "tools", "logs", "temp", "docker",
  "vms", "trash", "backups", "shared", "android", "apps", "projects", "system", "other",
] as const;

/** Groups in the list, in their fixed display order. */
export type Category = (typeof categories)[number];

const titles: Record<Category, string> = {
  snapshots: "Time Machine snapshots",
  simulators: "Simulator devices",
  runtimes: "Simulator runtimes",
  xcode: "Xcode",
  packages: "Package managers",
  tools: "Developer tool data",
  logs: "Logs & diagnostics",
  temp: "Temporary files",
  docker: "Docker",
  vms: "Virtual machines",
  trash: "Trash",
  backups: "iOS device backups",
  shared: "Shared & other users",
  android: "Android",
  apps: "App data & caches",
  projects: "Project build folders",
  system: "System",
  other: "Other large folders",
};

export function categoryTitle(c: Category): string {
  return titles[c];
}

/**
 * How much thought a deletion needs. safe: the owning tool or macOS
 * rebuilds it. review: deletable, but something real is lost. manual: this
 * app never deletes it; the row shows how instead.
 */
export type Safety = "safe" | "review" | "manual";

export function safetyLabel(s: Safety): string {
  return s === "safe" ? "Safe" : s === "review" ? "Review" : "Manual";
}

export type Action =
  | { kind: "remove_paths"; paths: string[] }
  /** Deletes every entry inside each directory and keeps the directories. */
  | { kind: "empty_directories"; dirs: string[] }
  /** Deletes regular files not modified for `days`, then folders that left empty. */
  | { kind: "prune_older_than"; dir: string; days: number }
  | { kind: "command"; program: string; args: string[] }
  /** A shell script run as root behind the administrator prompt. */
  | { kind: "privileged"; script: string }
  /** Files a booted simulator has mapped cannot be deleted, not even by root. */
  | { kind: "shutdown_simulators" }
  | { kind: "erase_simulator"; udid: string }
  /** Runs in order and stops at the first failure. */
  | { kind: "steps"; steps: Action[] }
  | { kind: "manual"; text: string };

export interface Item {
  id: string;
  category: Category;
  name: string;
  detail: string;
  /** null when the size cannot be measured, such as APFS snapshots. */
  size: number | null;
  safety: Safety;
  action: Action;
  /** The folder Finder opens; null when there is none. */
  reveal: string | null;
  /** Newest modification under the location; null means not measured. */
  modified: number | null;
  /** Locations counted here beyond the action and reveal paths. */
  alsoClaims: string[];
}

export function bytesOf(i: Item): number {
  return i.size ?? 0;
}

export function isManual(a: Action): boolean {
  return a.kind === "manual";
}

export function commandLine(program: string, args: string[]): string {
  return [program, ...args].join(" ");
}

/** Exactly what runs, one line per operation, shown before anything does. */
export function plan(a: Action, out: string[] = []): string[] {
  switch (a.kind) {
    case "remove_paths":
      for (const p of a.paths) out.push(`Delete ${p}`);
      break;
    case "empty_directories":
      for (const d of a.dirs) out.push(`Delete everything inside ${d}`);
      break;
    case "prune_older_than":
      out.push(`Delete files older than ${a.days} days in ${a.dir}`);
      break;
    case "command":
      out.push(commandLine(a.program, a.args));
      break;
    case "privileged":
      out.push(`As administrator: ${a.script}`);
      break;
    case "shutdown_simulators":
      out.push("Shut every simulator down first");
      break;
    case "erase_simulator":
      out.push(`/usr/bin/xcrun simctl shutdown ${a.udid}`);
      out.push(`/usr/bin/xcrun simctl erase ${a.udid}`);
      break;
    case "steps":
      for (const s of a.steps) plan(s, out);
      break;
    case "manual":
      break;
  }
  return out;
}

/** Filesystem locations this action deletes from. */
export function actionPaths(a: Action, out: string[] = []): string[] {
  switch (a.kind) {
    case "remove_paths":
      out.push(...a.paths);
      break;
    case "empty_directories":
      out.push(...a.dirs);
      break;
    case "prune_older_than":
      out.push(a.dir);
      break;
    case "steps":
      for (const s of a.steps) actionPaths(s, out);
      break;
    default:
      break;
  }
  return out;
}

/** Running it shows the administrator prompt. */
export function needsAdmin(a: Action): boolean {
  if (a.kind === "privileged") return true;
  if (a.kind === "steps") return a.steps.some(needsAdmin);
  return actionPaths(a).some(needsRoot);
}

export function shutsDownSimulators(a: Action): boolean {
  if (a.kind === "shutdown_simulators" || a.kind === "erase_simulator") return true;
  if (a.kind === "steps") return a.steps.some(shutsDownSimulators);
  return false;
}

export function idleDays(i: Item, now: number): number | null {
  if (i.modified === null) return null;
  if (now <= i.modified) return 0;
  return Math.floor((now - i.modified) / 86_400);
}

/** "3 months idle", or null below a fortnight, where age says nothing. */
export function idleLabel(i: Item, now: number): string | null {
  const days = idleDays(i, now);
  if (days === null || days < 14) return null;
  let n = days;
  let unit = "day";
  if (days >= 365) {
    n = Math.floor(days / 365);
    unit = "year";
  } else if (days >= 30) {
    n = Math.floor(days / 30);
    unit = "month";
  }
  return `${n} ${unit}${n === 1 ? "" : "s"} idle`;
}

/** Every location this item accounts for, so the catch-all skips it. */
export function claimedPaths(i: Item): string[] {
  const out = actionPaths(i.action);
  if (i.reveal !== null) out.push(i.reveal);
  out.push(...i.alsoClaims);
  return out;
}

/** Matches the name, the detail, or the category title. */
export function matches(i: Item, filter: string): boolean {
  const needle = filter.trim().toLowerCase();
  if (needle.length === 0) return true;
  return (
    i.name.toLowerCase().includes(needle) ||
    i.detail.toLowerCase().includes(needle) ||
    categoryTitle(i.category).toLowerCase().includes(needle)
  );
}

/** Largest first, equal sizes by id, so a scan is reproducible. */
export function bySize(a: Item, b: Item): number {
  const d = bytesOf(b) - bytesOf(a);
  if (d !== 0) return d;
  return a.id < b.id ? -1 : a.id > b.id ? 1 : 0;
}

function trimZeros(text: string): string {
  const dot = text.indexOf(".");
  if (dot < 0) return text;
  // Trailing zeros after the dot only: "10.00" is "10", never "1".
  let end = text.length;
  while (end > dot + 1 && text[end - 1] === "0") end--;
  if (text[end - 1] === ".") end--;
  return text.slice(0, end);
}

const units = [
  { name: "KB", decimals: 0 },
  { name: "MB", decimals: 1 },
  { name: "GB", decimals: 2 },
  { name: "TB", decimals: 2 },
  { name: "PB", decimals: 2 },
];

/** Finder-style decimal sizes: "598 KB", "33.6 MB", "1.6 GB", "205.94 GB". */
export function formatBytes(bytes: number): string {
  if (bytes < 1_000) return `${Math.max(0, Math.floor(bytes))} bytes`;
  let value = bytes / 1_000;
  let unit = 0;
  for (;;) {
    const shown = value.toFixed(units[unit].decimals);
    // 999.99 MB rounds to 1000.0 MB; Finder says 1 GB.
    if (parseFloat(shown) >= 1_000 && unit + 1 < units.length) {
      value /= 1_000;
      unit++;
      continue;
    }
    return `${trimZeros(shown)} ${units[unit].name}`;
  }
}
