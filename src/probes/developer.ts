// Time Machine snapshots, simulators, simulator runtimes and Xcode.
import { type Action, type Item, bySize } from "../item.ts";
import { type Scan, item, nameOf } from "../scan.ts";
import { probe } from "../proc.ts";
import { exists, MB, subdirectories } from "../sys.ts";
import { parseIso8601 } from "../time.ts";

const xcrun = "/usr/bin/xcrun";

function obj(v: unknown): Record<string, unknown> | null {
  return typeof v === "object" && v !== null && !Array.isArray(v) ? (v as Record<string, unknown>) : null;
}

function str(v: unknown): string | null {
  return typeof v === "string" ? v : null;
}

/** A JSON number truncated toward zero, or null for anything else. */
function integer(v: unknown): number | null {
  return typeof v === "number" && Number.isFinite(v) ? Math.trunc(v) : null;
}

/** A size field that may be missing; negative counts as missing. */
function unsigned(v: unknown): number | null {
  const n = integer(v);
  return n === null || n < 0 ? null : n;
}

function bool(v: unknown): boolean {
  return v === true;
}

/** APFS keeps hourly Time Machine snapshots on the boot volume. Finder
 * counts their blocks as System Data, and APFS does not report their size. */
export function snapshots(s: Scan): Item[] {
  const out: Item[] = [];
  if (!s.env.system) return out;
  const listing = probe("/usr/bin/tmutil", ["listlocalsnapshots", "/"]);
  if (listing === null) return out;
  let count = 0;
  for (const line of listing.split("\n")) {
    if (line.includes("com.apple.TimeMachine")) count += 1;
  }
  if (count === 0) return out;
  out.push(
    item({
      id: "snapshots",
      category: "snapshots",
      name: `${count} local snapshot${count === 1 ? "" : "s"}`,
      detail: "APFS snapshots Time Machine keeps between backups. APFS does not report their size; the next backup makes a new one.",
      size: null,
      safety: "safe",
      action: {
        kind: "privileged",
        script: "tmutil deletelocalsnapshots / ; tmutil thinlocalsnapshots / 9999999999999 4",
      },
    }),
  );
  return out;
}

export function simulators(s: Scan): Item[] {
  const out: Item[] = [];
  const root = s.at("Library/Developer/CoreSimulator");
  if (!s.env.system || !exists(root) || s.env.developerDir === null) return out;

  const caches: string[] = [];
  let cacheBytes = 0;
  let devicesCounted = 0;
  const listing = s.simctl(["list", "devices", "-j"]);
  if (listing !== null) {
    const byRuntime = obj(listing);
    if (byRuntime === null) return out;
    const devices = obj(byRuntime["devices"]);
    if (devices === null) return out;
    for (const runtimeKey of Object.keys(devices)) {
      const runtime = runtimeName(runtimeKey);
      const list = devices[runtimeKey];
      if (!Array.isArray(list)) continue;
      for (const deviceValue of list as unknown[]) {
        const device = obj(deviceValue);
        if (device === null) continue;
        const name = str(device["name"]);
        if (name === null) continue;
        const udid = str(device["udid"]);
        if (udid === null) continue;
        const dataPath = str(device["dataPath"]);
        if (dataPath === null) continue;
        const dataSize = unsigned(device["dataPathSize"]);
        const available = device["isAvailable"];
        if (available === undefined) continue;
        if (!bool(available)) {
          out.push(
            item({
              id: `sim-unavailable-${udid}`,
              category: "simulators",
              name: `Unavailable: ${name}`,
              detail: `Its runtime (${runtime}) is no longer installed, so this device cannot boot again.`,
              size: dataSize,
              safety: "safe",
              action: { kind: "command", program: xcrun, args: ["simctl", "delete", udid] },
              reveal: dataPath,
            }),
          );
          continue;
        }
        devicesCounted += 1;
        let deviceBytes = 0;
        for (const sub of ["/Library/Caches", "/tmp"]) {
          const path = `${dataPath}${sub}`;
          if (!exists(path)) continue;
          deviceBytes += s.measure(path).bytes;
          caches.push(path);
        }
        cacheBytes += deviceBytes;
        const eraseSize = dataSize === null ? null : Math.max(0, dataSize - deviceBytes);
        if (eraseSize !== null && eraseSize >= 100 * MB) {
          out.push(
            item({
              id: `sim-erase-${udid}`,
              category: "simulators",
              name: `Erase ${name}`,
              detail: `Resets this ${runtime} simulator to factory state. Installed apps and their data are lost.`,
              size: eraseSize,
              safety: "review",
              action: { kind: "erase_simulator", udid },
              reveal: dataPath,
            }),
          );
        }
      }
    }
  }

  // The shared dyld cache, rebuilt at the next boot.
  const dyld = `${root}/Caches/dyld`;
  if (exists(dyld)) {
    cacheBytes += s.measure(dyld).bytes;
    caches.push(dyld);
  }
  if (caches.length > 0 && cacheBytes > 0) {
    const steps: Action[] = [
      { kind: "shutdown_simulators" },
      { kind: "empty_directories", dirs: caches },
    ];
    out.unshift(
      item({
        id: "sim-caches",
        category: "simulators",
        name: `Device caches (${devicesCounted} devices)`,
        detail: "Each simulator's Caches and tmp, plus the shared dyld cache. Rebuilt at the next boot.",
        size: cacheBytes,
        safety: "safe",
        action: { kind: "steps", steps },
        reveal: `${root}/Devices`,
      }),
    );
  }

  // macOS refuses to unlink anything here, root included. It goes when
  // its runtime goes.
  const systemDyld = s.dirItem(
    "sim-system-dyld",
    "simulators",
    "System dyld cache",
    "One shared cache per installed runtime, built by CoreSimulator and protected by macOS.",
    "/Library/Developer/CoreSimulator/Caches/dyld",
    "manual",
    {
      kind: "manual",
      text: "Delete the runtime it belongs to (Simulator runtimes), or:\nxcrun simctl runtime delete <UUID>\nThe cache is rebuilt when the runtime is installed again.",
    },
    50 * MB,
  );
  if (systemDyld !== null) out.push(systemDyld);
  out.sort(bySize);
  return out;
}

function runtimeName(full: string): string {
  const prefix = "com.apple.CoreSimulator.SimRuntime.";
  return full.startsWith(prefix) ? full.slice(prefix.length) : full;
}

export function runtimes(s: Scan): Item[] {
  const out: Item[] = [];
  if (!s.env.system || s.env.developerDir === null) return out;
  const listing = s.simctl(["runtime", "list", "-j"]);
  if (listing === null) return out;
  // Which runtime each SDK builds against, and which runtimes still carry
  // a device. Missing either answer means "unused" is never claimed.
  let chosen: Set<string> | null = null;
  const matches = s.simctl(["runtime", "match", "list", "-j"]);
  if (matches !== null) {
    const map = obj(matches);
    if (map !== null) {
      const set = new Set<string>();
      for (const key of Object.keys(map)) {
        const perTarget = obj(map[key]);
        if (perTarget === null) continue;
        const build = str(perTarget["chosenRuntimeBuild"]);
        if (build === null) continue;
        set.add(build);
      }
      chosen = set;
    }
  }
  let devices: Record<string, unknown> | null = null;
  const deviceListing = s.simctl(["list", "devices", "-j"]);
  if (deviceListing !== null) {
    const top = obj(deviceListing);
    if (top !== null) {
      if (top["devices"] === undefined) return out;
      const map = obj(top["devices"]);
      if (map !== null) devices = map;
    }
  }
  const list = obj(listing);
  if (list === null) return out;
  for (const identifier of Object.keys(list)) {
    const runtime = obj(list[identifier]);
    if (runtime === null) continue;
    const deletable = runtime["deletable"];
    if (deletable === undefined || !bool(deletable)) continue;
    const version = str(runtime["version"]);
    if (version === null) continue;
    const build = str(runtime["build"]);
    if (build === null) continue;
    const runtimeId = str(runtime["runtimeIdentifier"]);
    if (runtimeId === null) continue;
    const platform = platformName(runtime["platformIdentifier"]);
    const lastUsed = runtime["lastUsedAt"];
    let unused = false;
    if (chosen !== null && !chosen.has(build)) {
      unused = devices === null || devices[runtimeId] === undefined;
    }
    const size = unsigned(runtime["sizeBytes"]);
    let modified: number | null = null;
    if (typeof lastUsed === "string") modified = parseIso8601(lastUsed);
    const name = unused
      ? `${platform} ${version} (${build}) · unused`
      : `${platform} ${version} (${build})`;
    const detail = unused
      ? "No installed Xcode builds against it and no simulator uses it. Xcode > Settings > Components can download it again."
      : "Simulators on this runtime stop working. Xcode > Settings > Components can download it again.";
    let fullDetail = detail;
    if (typeof lastUsed === "string" && lastUsed.length >= 10) {
      fullDetail = `Last used ${lastUsed.slice(0, 10)}. ${detail}`;
    }
    const path = runtime["path"];
    out.push(
      item({
        id: `runtime-${identifier}`,
        category: "runtimes",
        name,
        detail: fullDetail,
        size,
        safety: "review",
        action: { kind: "command", program: xcrun, args: ["simctl", "runtime", "delete", identifier] },
        reveal: typeof path === "string" ? path : null,
        modified,
      }),
    );
  }
  out.sort(bySize);
  return out;
}

function platformName(identifier: unknown): string {
  const full = str(identifier) ?? "";
  if (full === "com.apple.platform.iphonesimulator") return "iOS";
  if (full === "com.apple.platform.watchsimulator") return "watchOS";
  if (full === "com.apple.platform.appletvsimulator") return "tvOS";
  if (full === "com.apple.platform.xrsimulator") return "visionOS";
  const dot = full.lastIndexOf(".");
  return dot >= 0 ? full.slice(dot + 1) : full;
}

export function xcode(s: Scan): Item[] {
  const out: Item[] = [];
  const root = s.at("Library/Developer/Xcode");
  const entries: { name: string; relative: string; detail: string; safety: "safe" | "review" }[] = [
    { name: "DerivedData", relative: "DerivedData", detail: "Build products and indexes. Xcode rebuilds them on the next build.", safety: "safe" },
    { name: "iOS DeviceSupport", relative: "iOS DeviceSupport", detail: "Symbols copied from iPhones and iPads. Copied again on the next connection.", safety: "safe" },
    { name: "watchOS DeviceSupport", relative: "watchOS DeviceSupport", detail: "Symbols copied from Apple Watches.", safety: "safe" },
    { name: "tvOS DeviceSupport", relative: "tvOS DeviceSupport", detail: "Symbols copied from Apple TVs.", safety: "safe" },
    { name: "visionOS DeviceSupport", relative: "visionOS DeviceSupport", detail: "Symbols copied from Vision Pro.", safety: "safe" },
    { name: "Preview simulators", relative: "UserData/Previews/Simulator Devices", detail: "Devices SwiftUI previews start. Created again on demand.", safety: "safe" },
    { name: "Archives", relative: "Archives", detail: "Release archives with dSYMs. Keep any build whose crashes you still symbolicate.", safety: "review" },
  ];
  for (const entry of entries) {
    const path = `${root}/${entry.relative}`;
    const found = s.dirItem(
      `xcode-${entry.relative}`,
      "xcode",
      entry.name,
      entry.detail,
      path,
      entry.safety,
      { kind: "empty_directories", dirs: [path] },
      1,
    );
    if (found !== null) out.push(found);
  }
  const xcodeCaches = s.at("Library/Caches/com.apple.dt.Xcode");
  const caches = s.dirItem(
    "xcode-caches",
    "xcode",
    "Xcode caches",
    "Documentation and download caches.",
    xcodeCaches,
    "safe",
    { kind: "empty_directories", dirs: [xcodeCaches] },
    MB,
  );
  if (caches !== null) out.push(caches);

  if (!s.env.system) return out;
  // Without an answer there is no telling which Xcode is in use, and
  // offering the active one is the mistake to avoid.
  const active = s.env.developerDir;
  if (active === null) return out;
  for (const app of subdirectories("/Applications")) {
    const name = nameOf(app);
    if (!name.startsWith("Xcode") || !name.endsWith(".app")) continue;
    if (active.startsWith(app)) continue;
    const found = s.dirItem(
      `xcode-app-${name}`,
      "xcode",
      `Inactive ${name}`,
      `Not the selected developer directory (${active}).`,
      app,
      "review",
      { kind: "remove_paths", paths: [app] },
      1,
    );
    if (found !== null) out.push(found);
  }
  out.sort(bySize);
  return out;
}
