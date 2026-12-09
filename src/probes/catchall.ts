//! The safety net: every large folder no other probe explained.
import { isProtected } from "../guard.ts";
import { type Item, bySize } from "../item.ts";
import { type Scan, MB, abbreviate, extensionIs, item, nameOf, stemOf } from "../scan.ts";
import * as sys from "../sys.ts";
import { projectRootsOutsideDocuments } from "./user_data.ts";

const largeThreshold = 500 * MB;
const largeDepth = 4;

/**
 * Walks the places Finder folds into System Data and reports every folder
 * over 500 MB that no other item accounts for. `claimed` holds the paths
 * the probes already cover, so those trees are not walked twice.
 */
export function largeFolders(s: Scan, claimed: Set<string>): Item[] {
  const out: Item[] = [];

  const roots: string[] = [s.env.home];
  if (s.env.system) {
    for (const root of ["/Library", "/private/var", "/opt", "/usr/local", "/Users/Shared"]) roots.push(root);
  }
  // Other categories in Storage settings, or the person's own work, which
  // no delete regenerates. Their build folders still get their own rows.
  const excluded: string[] = [
    "Pictures", "Music", "Movies", "Desktop", "Documents", "Downloads",
    "Library/Messages", "Library/Mail", "Library/Containers/com.apple.mail", "Library/Mobile Documents",
    "Applications", "Library/CloudStorage",
  ];
  for (const relative of projectRootsOutsideDocuments) excluded.push(relative);
  for (let i = 0; i < excluded.length; i++) excluded[i] = s.at(excluded[i]);
  if (!s.env.fullDiskAccess) {
    excluded.push(s.at("Library/Containers"));
    excluded.push(s.at("Library/Group Containers"));
  }
  // Every user's live temp and cache folders; the temp probe prunes your
  // own safely.
  excluded.push("/private/var/folders");

  // One skip set for the walk: the claimed trees plus the excluded ones.
  const skip: string[] = [];
  for (const p of excluded) skip.push(p);
  for (const p of claimed) skip.push(p);

  const apps = installedApps(s);
  const sizes = new Map<string, number>();
  const visit = new Visit(s, claimed, excluded, apps, sizes);
  for (const root of roots) {
    if (!sys.exists(root) || !sys.onBootVolume(root)) continue;
    const one = sys.directorySizes(root, largeDepth, skip);
    for (const entry of one) sizes.set(entry[0], entry[1]);
    for (const child of sys.subdirectories(root)) visit.visit(child, 1, out);
  }
  out.sort(bySize);
  return out;
}

class Visit {
  constructor(
    readonly s: Scan,
    readonly claimed: Set<string>,
    readonly excluded: string[],
    readonly apps: InstalledApps,
    readonly sizes: Map<string, number>,
  ) {}

  private blocked(dir: string): boolean {
    for (const p of this.excluded) if (sys.isWithin(dir, p)) return true;
    for (const p of this.claimed) if (sys.isWithin(dir, p)) return true;
    return false;
  }

  visit(dir: string, depth: number, out: Item[]): void {
    if (this.blocked(dir)) return;
    const bytes = this.sizes.get(dir);
    if (bytes === undefined) return;
    if (bytes < largeThreshold) return;
    const name = nameOf(dir);
    let holdsClaimed = false;
    for (const p of this.claimed) {
      if (p !== dir && sys.isWithin(p, dir)) {
        holdsClaimed = true;
        break;
      }
    }
    // A folder the reclaimer would refuse, such as ~/Library/Caches, is
    // never one row: what is inside it is the answer.
    if (holdsClaimed || name === "Library" || name === "Application Support" || isProtected(dir, this.s.env.home)) {
      if (depth < largeDepth) {
        for (const child of sys.subdirectories(dir)) this.visit(child, depth + 1, out);
      }
      return;
    }
    const owner = describeOwner(dir, this.apps);
    // Outside your home and /Users/Shared, an unexplained folder belongs
    // to macOS or an installer. It is shown, never offered for deletion.
    const yours = sys.isWithin(dir, this.s.env.home) || sys.isWithin(dir, "/Users/Shared");
    const detail = yours
      ? `${owner ?? "Not one this app recognises."} Open it in Finder and decide.`
      : owner ?? "System data this app does not recognise.";
    out.push(
      item({
        id: `other-${dir}`,
        category: "other",
        name: abbreviate(dir, this.s.env.home),
        detail,
        size: bytes,
        safety: yours ? "review" : "manual",
        action: yours
          ? { kind: "remove_paths", paths: [dir] }
          : {
              kind: "manual",
              text: "macOS or an installer manages this folder. Remove the software that owns it, or leave it to macOS.",
            },
        reveal: dir,
        modified: sys.shallowModified(dir),
      }),
    );
  }
}

/** Installed apps by bundle identifier and by name, to say who made a folder and, more usefully, when that app is gone. */
export interface InstalledApps {
  byIdentifier: Map<string, string>;
  names: string[];
}

export function installedApps(s: Scan): InstalledApps {
  const apps: InstalledApps = { byIdentifier: new Map<string, string>(), names: [] };
  const locations: string[] = [s.at("Applications")];
  if (s.env.system) {
    for (const location of ["/Applications", "/Applications/Utilities", "/System/Applications", "/System/Applications/Utilities"]) {
      locations.push(location);
    }
  }
  for (const location of locations) {
    for (const app of sys.subdirectories(location)) {
      if (!extensionIs(app, "app")) continue;
      const name = stemOf(app);
      const identifier = sys.plistString(`${app}/Contents/Info.plist`, "CFBundleIdentifier");
      if (identifier !== null) apps.byIdentifier.set(identifier.toLowerCase(), name);
      apps.names.push(name);
    }
  }
  return apps;
}

/** A sentence naming who made `dir`, or null when its path does not say. */
export function describeOwner(dir: string, apps: InstalledApps): string | null {
  const parts: string[] = [];
  for (const part of dir.split("/")) {
    if (part.length === 0) continue;
    if (parts.length >= 16) return null;
    parts.push(part);
  }
  let library = 0;
  let found = false;
  for (let i = 0; i < parts.length; i++) {
    if (parts[i] === "Library") {
      library = i;
      found = true;
    }
  }
  if (!found) return null;
  if (library + 1 < parts.length && parts[library + 1] === "Metadata") {
    return "Spotlight's index of this Mac's files. macOS maintains it; excluding folders in System Settings > Spotlight shrinks it.";
  }
  if (library + 2 >= parts.length) return null;
  const parent = parts[library + 1];
  const owner = parts[library + 2];
  const known = [
    "Application Support", "Containers", "Group Containers", "Caches",
    "Logs", "HTTPStorages", "WebKit", "Saved Application State",
  ];
  let knownParent = false;
  for (const candidate of known) {
    if (candidate === parent) {
      knownParent = true;
      break;
    }
  }
  if (!knownParent) return null;
  if (looksLikeBundleId(owner)) {
    const id = stripTeamPrefix(owner).toLowerCase();
    const name = apps.byIdentifier.get(id);
    if (name !== undefined) return `Belongs to ${name}.`;
    return `Left by ${owner}, which is no longer installed on this Mac.`;
  }
  let exact: string | null = null;
  let prefix: string | null = null;
  for (const candidate of apps.names) {
    if (candidate === owner) {
      exact = candidate;
      break;
    }
    if (candidate.length > owner.length && candidate.startsWith(owner) && candidate.charCodeAt(owner.length) === 32) {
      if (prefix === null) prefix = candidate;
    }
  }
  const name = exact ?? prefix;
  if (name === null) return null;
  return `Belongs to ${name}.`;
}

function looksLikeBundleId(name: string): boolean {
  let dots = 0;
  for (let i = 0; i < name.length; i++) {
    const c = name.charCodeAt(i);
    if (c === 46) dots += 1;
    if (c === 32) return false;
  }
  return dots >= 2;
}

/** Group containers carry a team prefix (`UBF8T346G9.Office`) or `group.`. */
function stripTeamPrefix(name: string): string {
  const dot = name.indexOf(".");
  const first = dot < 0 ? name : name.slice(0, dot);
  let team = first.length === 10;
  if (team) {
    for (let i = 0; i < first.length; i++) {
      const c = first.charCodeAt(i);
      const digit = c >= 48 && c <= 57;
      const upper = c >= 65 && c <= 90;
      if (!digit && !upper) {
        team = false;
        break;
      }
    }
  }
  if (team || first === "group") return name.slice(Math.min(first.length + 1, name.length));
  return name;
}
