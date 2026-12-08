// Time Machine snapshots, simulators, simulator runtimes and Xcode.
import { type Action, type Item, bySize } from "../item.ts";
import { type Scan, item, nameOf } from "../scan.ts";
import { probe } from "../proc.ts";
import { exists, MB, subdirectories } from "../sys.ts";
import { parseIso8601 } from "../time.ts";

const xcrun = "/usr/bin/xcrun";

type SimDevice = {
  name?: string;
  udid?: string;
  dataPath?: string;
  dataPathSize?: number;
  isAvailable?: boolean;
};

type DeviceList = { devices?: Record<string, SimDevice[]> };

type SimRuntime = {
  deletable?: boolean;
  version?: string;
  build?: string;
  runtimeIdentifier?: string;
  platformIdentifier?: string;
  lastUsedAt?: string;
  sizeBytes?: number;
  path?: string;
};

type RuntimeMatches = Record<string, { chosenRuntimeBuild?: string }>;

/** A JSON number truncated toward zero, or null for anything else. */
function integer(v: number | undefined): number | null {
  return v !== undefined && Number.isFinite(v) ? Math.trunc(v) : null;
}

/** A size field that may be missing; negative counts as missing. */
function unsigned(v: number | undefined): number | null {
  const n = integer(v);
  return n === null || n < 0 ? null : n;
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
  const listing = s.simctl<DeviceList>(["list", "devices", "-j"]);
  if (listing !== null) {
    const devices = listing.devices;
    if (devices === undefined) return out;
    for (const runtimeKey of Object.keys(devices)) {
      const runtime = runtimeName(runtimeKey);
      for (const device of devices[runtimeKey] ?? []) {
        const name = device.name;
        if (name === undefined) continue;
        const udid = device.udid;
        if (udid === undefined) continue;
        const dataPath = device.dataPath;
        if (dataPath === undefined) continue;
        const dataSize = unsigned(device.dataPathSize);
        const available = device.isAvailable;
        if (available === undefined) continue;
        if (!available) {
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
  const list = s.simctl<Record<string, SimRuntime>>(["runtime", "list", "-j"]);
  if (list === null) return out;
  // Which runtime each SDK builds against, and which runtimes still carry
  // a device. Missing either answer means "unused" is never claimed.
  let chosen: Set<string> | null = null;
  const matches = s.simctl<RuntimeMatches>(["runtime", "match", "list", "-j"]);
  if (matches !== null) {
    const set = new Set<string>();
    for (const key of Object.keys(matches)) {
      const build = matches[key]?.chosenRuntimeBuild;
      if (build === undefined) continue;
      set.add(build);
    }
    chosen = set;
  }
  let devices: Record<string, SimDevice[]> | null = null;
  const deviceListing = s.simctl<DeviceList>(["list", "devices", "-j"]);
  if (deviceListing !== null) {
    if (deviceListing.devices === undefined) return out;
    devices = deviceListing.devices;
  }
  for (const identifier of Object.keys(list)) {
    const runtime = list[identifier];
    if (runtime === undefined) continue;
    if (runtime.deletable !== true) continue;
    const version = runtime.version;
    if (version === undefined) continue;
    const build = runtime.build;
    if (build === undefined) continue;
    const runtimeId = runtime.runtimeIdentifier;
    if (runtimeId === undefined) continue;
    const platform = platformName(runtime.platformIdentifier ?? "");
    const lastUsed = runtime.lastUsedAt;
    let unused = false;
    if (chosen !== null && !chosen.has(build)) {
      unused = devices === null || devices[runtimeId] === undefined;
    }
    const size = unsigned(runtime.sizeBytes);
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
    const path = runtime.path;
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

function platformName(full: string): string {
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
