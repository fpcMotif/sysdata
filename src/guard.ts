// The ladder every path descends before it is trashed or deleted. Children
// of a protected folder may go; the folder itself never does. A symlinked
// ancestor must not smuggle the target into one either: the parent is
// resolved first and the whole path re-checked from its real location.
import * as sys from "./sys.ts";

export type Refusal =
  | "not_absolute"
  | "contains_dot"
  | "protected_folder"
  | "app_inside"
  | "symlinked_target"
  | "mounted_volume";

export function describe(r: Refusal): string {
  switch (r) {
    case "not_absolute":
      return "not an absolute path";
    case "contains_dot":
      return "it contains . or ..";
    case "protected_folder":
      return "it is a folder macOS or you depend on";
    case "app_inside":
      return "this app is running from inside it";
    case "symlinked_target":
      return "it resolves to a protected folder";
    case "mounted_volume":
      return "it is a mounted volume";
  }
}

const systemPaths = new Set([
  "/", "/System", "/Library", "/Applications", "/Users", "/Users/Shared", "/private", "/private/var",
  "/private/etc", "/usr", "/usr/local", "/opt", "/opt/homebrew", "/bin", "/sbin", "/Volumes",
]);

const homeTree = [
  "Library", "Documents", "Desktop", "Downloads", "Pictures", "Movies", "Music", "Public", "Applications",
  "Developer", ".Trash", ".ssh", ".gnupg", "Library/Keychains", "Library/Preferences", "Library/Caches",
  "Library/Application Support", "Library/Containers", "Library/Group Containers", "Library/Mobile Documents",
  "Library/CloudStorage",
];

/** Paths nothing may delete, whatever an item claims. Their children may go. */
export function isProtected(path: string, home: string): boolean {
  if (systemPaths.has(path) || path === home) return true;
  for (const rel of homeTree) if (path === `${home}/${rel}`) return true;
  return false;
}

let exe: string | null | undefined;

/** The first rule `path` breaks, or null when it may go. */
export function check(path: string, home: string): Refusal | null {
  if (!path.startsWith("/")) return "not_absolute";
  for (const segment of path.split("/")) if (segment === "." || segment === "..") return "contains_dot";
  // A trailing slash would make "/Users/x/" slip past the exact matches.
  const clean = path.length > 1 && path.endsWith("/") ? path.replace(/\/+$/, "") : path;
  if (clean.length === 0 || isProtected(clean, home)) return "protected_folder";
  if (exe === undefined) exe = sys.executablePath();
  if (exe !== null && sys.isWithin(exe, clean)) return "app_inside";
  const parent = sys.dirName(clean);
  if (parent === null) return "protected_folder";
  const realParent = sys.realpath(parent);
  if (realParent !== null) {
    const real = sys.join(realParent, sys.baseName(clean));
    const realHome = sys.realpath(home) ?? home;
    if (isProtected(real, home) || isProtected(real, realHome)) return "symlinked_target";
    if (exe !== null && sys.isWithin(exe, real)) return "app_inside";
    const dev = sys.deviceOf(clean);
    const parentDev = sys.deviceOf(realParent, true);
    if (dev !== null && parentDev !== null && dev !== parentDev && !sys.isSymlink(clean)) return "mounted_volume";
  }
  return null;
}
