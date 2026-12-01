//! Device backups, shared folders, Android, per-app data and project build
//! folders.
import { type Action, type Item, type Safety, bySize } from "../item.ts";
import { type Scan, MB, abbreviate, extensionIs, item, nameOf, stemOf } from "../scan.ts";
import * as sys from "../sys.ts";
import { date } from "../time.ts";

export function backups(s: Scan): Item[] {
  const out: Item[] = [];
  const root = s.at("Library/Application Support/MobileSync/Backup");
  for (const backup of sys.subdirectories(root)) {
    const values = sys.plistValues(`${backup}/Info.plist`, ["Device Name", "Product Version", "Last Backup Date"]);
    const deviceValue = values.get("Device Name");
    const device = deviceValue !== undefined && deviceValue.kind === "text" ? deviceValue.text : nameOf(backup);
    const versionValue = values.get("Product Version");
    const version = versionValue !== undefined && versionValue.kind === "text" ? versionValue.text : "unknown iOS";
    const lastValue = values.get("Last Backup Date");
    const backedUp = lastValue !== undefined && lastValue.kind === "date" ? date(lastValue.seconds) : "an unknown date";
    const found = s.dirItem(
      `backup-${nameOf(backup)}`,
      "backups",
      device,
      `${version}, last backed up ${backedUp}. The only local copy of this device unless iCloud has one too.`,
      backup,
      "review",
      { kind: "remove_paths", paths: [backup] },
      1,
    );
    if (found !== null) out.push(found);
  }
  out.sort(bySize);
  return out;
}

export function shared(s: Scan): Item[] {
  const out: Item[] = [];
  if (!s.env.system) return out;
  const candidates: string[] = [];
  for (const entry of sys.subdirectories("/Users/Shared")) {
    // Apps such as BlueStacks keep whole disks under
    // Shared/Library/Application Support.
    if (nameOf(entry) === "Library") {
      const appSupport = `${entry}/Application Support`;
      if (sys.exists(appSupport)) {
        for (const folder of sys.subdirectories(appSupport)) candidates.push(folder);
        continue;
      }
    }
    candidates.push(entry);
  }
  for (const candidate of candidates) {
    const found = s.dirItem(
      `shared-${candidate}`,
      "shared",
      nameOf(candidate),
      "In /Users/Shared, which Storage settings counts as Other Users & Shared. Owned by the app that made it.",
      candidate,
      "review",
      { kind: "remove_paths", paths: [candidate] },
      20 * MB,
    );
    if (found !== null) out.push(found);
  }

  const me = nameOf(s.env.home);
  for (const account of sys.subdirectories("/Users")) {
    const name = nameOf(account);
    if (name === me || name === "Shared") continue;
    const bytes = s.measure(account).bytes;
    out.push(
      item({
        id: `shared-user-${name}`,
        category: "shared",
        name: `Account: ${name}`,
        detail: bytes > 0 ? "Another user's home folder." : "Another user's home folder, not readable from this account.",
        size: bytes > 0 ? bytes : null,
        safety: "manual",
        action: { kind: "manual", text: "System Settings > Users & Groups > select the account > remove." },
        reveal: account,
      }),
    );
  }
  out.sort(bySize);
  return out;
}

interface Job {
  id: string;
  name: string;
  detail: string;
  path: string;
  safety: Safety;
  action: Action;
  min: number;
}

export function android(s: Scan): Item[] {
  const out: Item[] = [];
  const jobs: Job[] = [];

  const avdRoot = s.at(".android/avd");
  for (const avd of sys.subdirectories(avdRoot)) {
    if (!extensionIs(avd, "avd")) continue;
    const ini = `${avdRoot}/${stemOf(avd)}.ini`;
    jobs.push({
      id: `android-avd-${nameOf(avd)}`,
      name: `Emulator: ${stemOf(avd)}`,
      detail: "Android Virtual Device disk. Everything installed on this emulator is lost.",
      path: avd,
      safety: "review",
      action: { kind: "remove_paths", paths: [avd, ini] },
      min: 1,
    });
  }

  const sdk = sys.env("ANDROID_HOME") ?? s.at("Library/Android/sdk");
  for (const image of sys.subdirectories(`${sdk}/system-images`)) {
    jobs.push({
      id: `android-image-${nameOf(image)}`,
      name: `System image ${nameOf(image)}`,
      detail: "Emulator OS image. Emulators built on it stop booting; SDK Manager reinstalls it.",
      path: image,
      safety: "review",
      action: { kind: "remove_paths", paths: [image] },
      min: 1,
    });
  }
  const components: { folder: string; label: string; min: number }[] = [
    { folder: "platforms", label: "Platform", min: 20 * MB },
    { folder: "build-tools", label: "Build tools", min: 20 * MB },
    { folder: "ndk", label: "NDK", min: 20 * MB },
    { folder: "cmake", label: "CMake", min: 20 * MB },
    { folder: "sources", label: "Sources", min: 20 * MB },
    { folder: "emulator", label: "SDK emulator", min: 20 * MB },
    { folder: "cmdline-tools", label: "SDK cmdline-tools", min: 20 * MB },
    { folder: "platform-tools", label: "SDK platform-tools", min: 20 * MB },
    { folder: "extras", label: "SDK extras", min: 20 * MB },
    { folder: "skins", label: "SDK skins", min: 20 * MB },
    { folder: "licenses", label: "SDK licenses", min: 20 * MB },
  ];
  for (const component of components) {
    const path = `${sdk}/${component.folder}`;
    jobs.push({
      id: `android-${component.folder}`,
      name: component.label,
      detail: "Android SDK component. SDK Manager reinstalls it.",
      path,
      safety: "review",
      action: { kind: "remove_paths", paths: [path] },
      min: component.min,
    });
  }
  const google = s.at("Library/Caches/Google");
  for (const cache of sys.subdirectories(google)) {
    const name = nameOf(cache);
    if (!name.startsWith("AndroidStudio")) continue;
    jobs.push({
      id: `android-studio-cache-${name}`,
      name: `${name} caches`,
      detail: "IDE indexes. Rebuilt at the next launch.",
      path: cache,
      safety: "safe",
      action: { kind: "empty_directories", dirs: [cache] },
      min: 10 * MB,
    });
  }

  for (const job of jobs) {
    const found = s.dirItem(job.id, "android", job.name, job.detail, job.path, job.safety, job.action, job.min);
    if (found !== null) out.push(found);
  }
  out.sort(bySize);
  return out;
}

const appThreshold = 200 * MB;
const cacheThreshold = 100 * MB;

const appleDetail = "Apple app data, partly synced with iCloud. This app does not delete it.";
const appleAction = "This is Apple's own app data, and part of it is the local copy of what syncs with iCloud. Clear it from the app that owns it, or see System Settings > General > Storage.";

export function isAppleOwned(name: string): boolean {
  return name.startsWith("com.apple.") || name.startsWith("group.com.apple.");
}

export function appData(s: Scan): Item[] {
  const out: Item[] = [];

  const claudeVm = s.at("Library/Application Support/Claude/vm_bundles");
  const claude = s.dirItem(
    "app-claude-vm",
    "apps",
    "Claude local VM bundles",
    "Virtual machine images for Claude's local sandbox. Downloaded again when the feature runs.",
    claudeVm,
    "review",
    { kind: "remove_paths", paths: [claudeVm] },
    appThreshold,
  );
  if (claude !== null) out.push(claude);
  const chromeModel = s.at("Library/Application Support/Google/Chrome/OptGuideOnDeviceModel");
  const chrome = s.dirItem(
    "app-chrome-model",
    "apps",
    "Chrome on-device AI model",
    "Gemini Nano. Disable chrome://flags/#optimization-guide-on-device-model first, or Chrome downloads it again.",
    chromeModel,
    "review",
    { kind: "remove_paths", paths: [chromeModel] },
    appThreshold,
  );
  if (chrome !== null) out.push(chrome);

  const coveredSupport = [
    "MobileSync", "Claude", "Google", "Slack", "discord", "zoom.us", "Spotify", "Adobe", "Steam", "Epic",
  ];
  scanChildren(s, out, s.at("Library/Application Support"), "app-support", "App data", "Deleting it resets that app.", "review", appThreshold, coveredSupport, false);
  // Each container is its own permission prompt until Full Disk Access
  // exists.
  if (s.env.fullDiskAccess) {
    const coveredContainers = [
      "com.microsoft.teams2", "com.apple.Safari", "com.apple.photolibraryd", "com.utmapp.UTM", "com.apple.mail", "com.docker.docker",
    ];
    scanChildren(s, out, s.at("Library/Containers"), "app-container", "Sandboxed app data", "Deleting it resets that app.", "review", appThreshold, coveredContainers, true);
    scanChildren(s, out, s.at("Library/Group Containers"), "app-group", "App group data", "Shared by an app and its extensions. Deleting it resets them.", "review", appThreshold, [], true);
  }
  const coveredCaches = [
    "Homebrew", "Yarn", "pip", "CocoaPods", "org.swift.swiftpm", "go-build", "Cypress", "ms-playwright", "com.apple.dt.Xcode",
    "Google", "Adobe", "com.apple.QuickLook.thumbnailcache",
  ];
  scanChildren(s, out, s.at("Library/Caches"), "app-cache", "Cache", "The app rebuilds it.", "safe", cacheThreshold, coveredCaches, false);
  // Google nests Chrome and Android Studio caches one level down; Android
  // owns the latter.
  const androidStudio: string[] = [];
  for (const entry of sys.subdirectories(s.at("Library/Caches/Google"))) {
    const name = nameOf(entry);
    if (name.startsWith("AndroidStudio")) androidStudio.push(name);
  }
  scanChildren(s, out, s.at("Library/Caches/Google"), "app-cache-google", "Cache", "The app rebuilds it.", "safe", cacheThreshold, androidStudio, false);

  out.sort(bySize);
  return out;
}

function scanChildren(
  s: Scan,
  out: Item[],
  root: string,
  prefix: string,
  label: string,
  detail: string,
  safety: Safety,
  threshold: number,
  skipping: string[],
  protectsAppleData: boolean,
): void {
  for (const entry of sys.subdirectories(root)) {
    const name = nameOf(entry);
    let skip = false;
    for (const candidate of skipping) {
      if (candidate === name) {
        skip = true;
        break;
      }
    }
    if (skip) continue;
    const apple = protectsAppleData && isAppleOwned(name);
    const found = s.dirItem(
      `${prefix}-${name}`,
      "apps",
      `${label}: ${name}`,
      apple ? appleDetail : detail,
      entry,
      apple ? "manual" : safety,
      apple ? { kind: "manual", text: appleAction } : { kind: "remove_paths", paths: [entry] },
      threshold,
    );
    if (found !== null) out.push(found);
  }
}

/** Build output folders and what recreates each. A folder named `target` or `.venv` counts only beside the manifest that proves what made it. */
interface Target {
  name: string;
  tool: string;
  manifest: string | null;
}

export const targets: Target[] = [
  { name: "node_modules", tool: "npm install", manifest: null },
  { name: ".build", tool: "swift build", manifest: null },
  { name: "Pods", tool: "pod install", manifest: null },
  { name: "DerivedData", tool: "the next build", manifest: null },
  { name: ".next", tool: "next build", manifest: null },
  { name: ".nuxt", tool: "nuxt build", manifest: null },
  { name: ".svelte-kit", tool: "vite build", manifest: null },
  { name: ".astro", tool: "astro build", manifest: null },
  { name: ".angular", tool: "the next build", manifest: null },
  { name: ".turbo", tool: "the next build", manifest: null },
  { name: ".parcel-cache", tool: "the next build", manifest: null },
  { name: ".expo", tool: "the next build", manifest: null },
  { name: "target", tool: "cargo build", manifest: "Cargo.toml" },
  { name: ".venv", tool: "uv sync", manifest: "pyproject.toml" },
  { name: ".gradle", tool: "the next Gradle build", manifest: "settings.gradle" },
];

/** Code folders outside Documents. Their build folders are listed one by one, and the catch-all never offers the folders themselves: they hold source. */
export const projectRootsOutsideDocuments = [
  "Developer", "Projects", "Projeler", "devv", "dev", "src", "code", "repos",
];

const projectRoots: string[] = ["Desktop", "Documents"];
for (const relative of projectRootsOutsideDocuments) projectRoots.push(relative);

const projectDepth = 4;
const projectThreshold = 30 * MB;

interface Found {
  folder: string;
  tool: string;
}

export function projects(s: Scan): Item[] {
  const out: Item[] = [];
  const found: Found[] = [];
  for (const relative of projectRoots) {
    const root = s.at(relative);
    if (s.isProtected(root)) continue;
    if (!sys.isDir(root) || sys.isSymlink(root)) continue;
    collect(s, root, 0, found);
  }
  for (const entry of found) {
    const project = sys.dirName(entry.folder);
    if (project === null) continue;
    const base = s.dirItem(
      `project-${entry.folder}`,
      "projects",
      `${nameOf(project)}/${nameOf(entry.folder)}`,
      `${abbreviate(project, s.env.home)}. Recreated by ${entry.tool}.`,
      entry.folder,
      "review",
      { kind: "remove_paths", paths: [entry.folder] },
      projectThreshold,
    );
    if (base === null) continue;
    // Dated by the project's own files: node_modules is as old as the
    // last install, which says nothing about the code beside it.
    base.modified = lastActivity(project) ?? base.modified;
    out.push(base);
  }
  out.sort(bySize);
  return out;
}

function collect(s: Scan, dir: string, depth: number, found: Found[]): void {
  if (depth > projectDepth) return;
  for (const child of sys.subdirectories(dir)) {
    const name = nameOf(child);
    let tool: string | null = null;
    for (const target of targets) {
      if (target.name !== name) continue;
      if (target.manifest !== null && !sys.exists(`${dir}/${target.manifest}`)) continue;
      tool = target.tool;
      break;
    }
    if (tool !== null) {
      found.push({ folder: child, tool });
      continue;
    }
    if (!name.startsWith(".") && name !== "Library") collect(s, child, depth + 1, found);
  }
}

/**
 * Newest file a person changed in a project: build folders and git's
 * object store are left out, git's index is counted. Bounded so a huge
 * repository costs no more than a small one.
 */
function lastActivity(project: string): number | null {
  return sys.projectModified(project);
}
