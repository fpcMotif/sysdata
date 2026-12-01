// Every probe, in display order. Each measures one family of locations and
// never changes anything. The names match the Swift and Zig builds, so
// `--only` selects the same probe in each.
import { largeFolders as catchAllFolders } from "./catchall.ts";
import { snapshots, simulators, runtimes, xcode } from "./developer.ts";
import { virtualMachines, appCaches } from "./media.ts";
import { probe as packagesProbe } from "./packages.ts";
import { logs, temp, docker, trash, misc } from "./system.ts";
import { probe as toolsProbe } from "./tools.ts";
import { backups, shared, android, appData, projects } from "./user_data.ts";
import type { Item } from "../item.ts";
import type { Scan } from "../scan.ts";

export interface Entry {
  name: string;
  run: (s: Scan) => Item[];
}

/** `--only` selects by these names; keep them aligned with scan.zig. */
export const registry: Entry[] = [
  { name: "snapshots", run: snapshots },
  { name: "simulators", run: simulators },
  { name: "runtimes", run: runtimes },
  { name: "xcode", run: xcode },
  { name: "packages", run: packagesProbe },
  { name: "tools", run: toolsProbe },
  { name: "logs", run: logs },
  { name: "temp", run: temp },
  { name: "docker", run: docker },
  { name: "vms", run: virtualMachines },
  { name: "trash", run: trash },
  { name: "backups", run: backups },
  { name: "shared", run: shared },
  { name: "android", run: android },
  { name: "app caches", run: appCaches },
  { name: "app data", run: appData },
  { name: "projects", run: projects },
  { name: "system", run: misc },
];

/** The catch-all: anything large the named probes did not explain. */
export function largeFolders(s: Scan, claimed: Set<string>): Item[] {
  return catchAllFolders(s, claimed);
}
