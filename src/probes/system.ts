// Logs, temporary files, Docker, the Trash and macOS's own locations.
import { type Item, type Safety, bySize } from "../item.ts";
import { MB, type Scan, item, nameOf, stemOf } from "../scan.ts";
import * as proc from "../proc.ts";
import * as sys from "../sys.ts";

export function logs(s: Scan): Item[] {
  const out: Item[] = [];
  if (s.env.system) {
    // The unified log store must be cleared with `log erase`; deleting
    // its files by hand corrupts it.
    const diagnostics = "/private/var/db/diagnostics";
    const uuidtext = "/private/var/db/uuidtext";
    const store = s.measure(diagnostics).bytes + s.measure(uuidtext).bytes;
    if (store > 0) {
      out.push(item({
        id: "log-unified",
        category: "logs",
        name: "Unified log store",
        detail: "The persisted system log in /private/var/db/diagnostics. Cleared with `log erase --all`.",
        size: store,
        safety: "safe",
        action: { kind: "privileged", script: "log erase --all" },
        reveal: diagnostics,
        alsoClaims: [uuidtext],
      }));
    }
    for (const entry of [
      {
        id: "log-system-reports",
        name: "System crash reports",
        detail: "Crash and hang reports for system processes.",
        path: "/Library/Logs/DiagnosticReports",
        script: "rm -rf /Library/Logs/DiagnosticReports/*",
      },
      {
        id: "log-asl",
        name: "Legacy ASL logs",
        detail: "Old-style system logs in /private/var/log/asl.",
        path: "/private/var/log/asl",
        script: "rm -f /private/var/log/asl/*.asl",
      },
    ]) {
      const measured = s.measure(entry.path);
      if (measured.bytes === 0) continue;
      out.push(item({
        id: entry.id,
        category: "logs",
        name: entry.name,
        detail: entry.detail,
        size: measured.bytes,
        safety: "safe",
        action: { kind: "privileged", script: entry.script },
        reveal: entry.path,
        modified: measured.newest,
      }));
    }
  }
  const userLogs = s.at("Library/Logs");
  const user = s.dirItem(
    "log-user",
    "logs",
    "User app logs",
    "~/Library/Logs, including your own crash reports and simulator logs.",
    userLogs,
    "safe",
    { kind: "empty_directories", dirs: [userLogs] },
    1,
  );
  if (user !== null) out.push(user);
  return out;
}

// macOS sweeps the per-user cache and temp folders only on reboot or under
// disk pressure. Files touched in the last few days are kept.
export function temp(s: Scan): Item[] {
  const out: Item[] = [];
  if (!s.env.system) return out;
  const keepDays = 3;
  const cutoff = sys.now() - keepDays * 86_400;
  for (const folder of [
    { id: "temp-cache", name: "User cache folder", key: sys.CS_DARWIN_USER_CACHE_DIR },
    { id: "temp-tmp", name: "User temp folder", key: sys.CS_DARWIN_USER_TEMP_DIR },
  ]) {
    const raw = sys.confstrPath(folder.key);
    if (raw === null) continue;
    const dir = sys.realpath(raw) ?? raw;
    const measured = sys.measureOlderThan(dir, cutoff);
    if (measured.bytes < MB) continue;
    out.push(item({
      id: folder.id,
      category: "temp",
      name: folder.name,
      detail: `${dir}. Only files older than ${keepDays} days are removed.`,
      size: measured.bytes,
      safety: "safe",
      action: { kind: "prune_older_than", dir, days: keepDays },
      reveal: dir,
      modified: measured.newest,
    }));
  }
  return out;
}

export function docker(s: Scan): Item[] {
  const out: Item[] = [];
  if (!s.env.system) return out;
  const vms = s.at("Library/Containers/com.docker.docker/Data/vms");
  let program: string | null = null;
  let df: string | null = null;
  const found = s.which("docker");
  if (found !== null && proc.probe(found, ["info"]) !== null) {
    program = found;
    df = proc.probe(found, ["system", "df", "--format", "{{json .}}"]);
  }
  if (program === null || df === null) {
    if (s.isProtected(vms)) return out;
    const image = s.dirItem(
      "docker-vm",
      "docker",
      "Docker disk image",
      "Docker is not running, so it cannot prune right now.",
      vms,
      "manual",
      { kind: "manual", text: "Start Docker Desktop, then:\ndocker system prune -f\ndocker builder prune -f" },
      100 * MB,
    );
    if (image !== null) out.push(image);
    return out;
  }
  const reveal = sys.exists(vms) ? vms : null;
  dockerItems(out, df, program, reveal);
  return out;
}

// One row per kind of thing Docker can let go of, each sized by what its
// own prune command frees. Volumes, where databases live, stay separate.
function dockerItems(out: Item[], df: string, program: string, reveal: string | null): void {
  const byType = new Map<string, number>();
  for (const line of df.split("\n")) {
    const trimmed = line.replace(/^[ \t\r]+/, "").replace(/[ \t\r]+$/, "");
    if (trimmed.length === 0) continue;
    let row: unknown;
    try {
      row = JSON.parse(trimmed);
    } catch {
      continue;
    }
    const kind = jsonString(row, "Type");
    if (kind === null) continue;
    const reclaimable = jsonString(row, "Reclaimable");
    if (reclaimable === null) continue;
    byType.set(kind, (byType.get(kind) ?? 0) + parseDockerSize(reclaimable));
  }
  const kinds: { kind: string; id: string; name: string; detail: string; safety: Safety; args: string[] }[] = [
    {
      kind: "Build Cache",
      id: "docker-build-cache",
      name: "Docker build cache",
      detail: "Layers kept to speed up the next build. `docker builder prune -a`; the next build recreates them.",
      safety: "safe",
      args: ["builder", "prune", "-a", "-f"],
    },
    {
      kind: "Images",
      id: "docker-images",
      name: "Unused Docker images",
      detail: "Images no container uses. `docker image prune -a`; pulled again when something runs them.",
      safety: "review",
      args: ["image", "prune", "-a", "-f"],
    },
    {
      kind: "Containers",
      id: "docker-containers",
      name: "Stopped Docker containers",
      detail: "Stopped containers and anything written inside them. `docker container prune`.",
      safety: "review",
      args: ["container", "prune", "-f"],
    },
    {
      kind: "Local Volumes",
      id: "docker-volumes",
      name: "Unused Docker volumes",
      detail: "Volumes no container is attached to. Databases often keep data here. `docker volume prune -a`.",
      safety: "review",
      args: ["volume", "prune", "-a", "-f"],
    },
  ];
  for (const k of kinds) {
    const bytes = byType.get(k.kind);
    if (bytes === undefined || bytes === 0) continue;
    out.push(item({
      id: k.id,
      category: "docker",
      name: k.name,
      detail: k.detail,
      size: bytes,
      safety: k.safety,
      action: { kind: "command", program, args: k.args.slice() },
      reveal,
    }));
  }
  out.sort(bySize);
}

function jsonString(v: unknown, key: string): string | null {
  if (typeof v !== "object" || v === null || Array.isArray(v)) return null;
  const value = (v as Record<string, unknown>)[key];
  return typeof value === "string" ? value : null;
}

// "1.211GB (45%)" → bytes.
export function parseDockerSize(text: string): number {
  const t = text.replace(/^[ \t]+/, "").replace(/[ \t]+$/, "");
  let end = 0;
  while (end < t.length) {
    const c = t.charCodeAt(end);
    if ((c >= 48 && c <= 57) || c === 46) end++;
    else break;
  }
  const digits = t.slice(0, end);
  const value = /^\d*\.?\d+$/.test(digits) ? parseFloat(digits) : 0;
  let unitEnd = end;
  while (unitEnd < t.length) {
    const c = t.charCodeAt(unitEnd);
    if ((c >= 65 && c <= 90) || (c >= 97 && c <= 122)) unitEnd++;
    else break;
  }
  const unit = t.slice(end, unitEnd).toLowerCase();
  const multiplier =
    unit === "kb" ? 1e3 : unit === "mb" ? 1e6 : unit === "gb" ? 1e9 : unit === "tb" ? 1e12 : 1;
  const bytes = value * multiplier;
  if (bytes <= 0) return 0;
  return Math.trunc(bytes);
}

export function trash(s: Scan): Item[] {
  const out: Item[] = [];
  const path = s.at(".Trash");
  const found = s.dirItem(
    "trash",
    "trash",
    "Trash",
    "Items waiting in the Trash. Emptying it is permanent.",
    path,
    "safe",
    { kind: "empty_directories", dirs: [path] },
    1,
  );
  if (found !== null) out.push(found);
  return out;
}

export function misc(s: Scan): Item[] {
  const out: Item[] = [];
  for (const folder of sys.subdirectories(s.at("Library/iTunes"))) {
    const name = nameOf(folder);
    if (!name.endsWith("Software Updates")) continue;
    const found = s.dirItem(
      `sys-ipsw-${name}`,
      "system",
      name,
      "Downloaded device firmware (.ipsw).",
      folder,
      "safe",
      { kind: "empty_directories", dirs: [folder] },
      1,
    );
    if (found !== null) out.push(found);
  }
  const mail = s.at("Library/Containers/com.apple.mail/Data/Library/Mail Downloads");
  if (!s.isProtected(mail)) {
    const found = s.dirItem(
      "sys-mail-downloads",
      "system",
      "Mail attachment downloads",
      "Attachments opened from Mail. The originals stay in the messages.",
      mail,
      "safe",
      { kind: "empty_directories", dirs: [mail] },
      MB,
    );
    if (found !== null) out.push(found);
  }
  const icloud = s.dirItem(
    "sys-icloud",
    "system",
    "iCloud Drive local copies",
    "Files kept on this Mac for offline use.",
    s.at("Library/Mobile Documents"),
    "manual",
    {
      kind: "manual",
      text: "System Settings > Apple Account > iCloud > Drive > turn on Optimize Mac Storage,\nor right-click a folder in Finder > Remove Download.",
    },
    500 * MB,
  );
  if (icloud !== null) out.push(icloud);
  const daemon = s.dirItem(
    "sys-daemon-containers",
    "system",
    "macOS service data",
    "Containers of macOS's own background services. This app does not delete them.",
    s.at("Library/Daemon Containers"),
    "manual",
    {
      kind: "manual",
      text: "macOS manages these. If one keeps growing, restart the Mac or update macOS; deleting them can break the service that owns them.",
    },
    500 * MB,
  );
  if (daemon !== null) out.push(daemon);
  if (s.env.system) systemWide(s, out);
  return out;
}

// macOS's own locations, named one by one, and only entries macOS lets
// anyone remove: data vaults and restricted entries refuse even root.
function systemWide(s: Scan, out: Item[]): void {
  const apps = sys.subdirectories("/Applications");
  for (const installer of apps) {
    const name = nameOf(installer);
    if (!(name.startsWith("Install macOS") && name.endsWith(".app"))) continue;
    const found = s.dirItem(
      `sys-installer-${name}`,
      "system",
      stemOf(installer),
      "A downloaded macOS installer. Software Update can download it again.",
      installer,
      "review",
      { kind: "remove_paths", paths: [installer] },
      1,
    );
    if (found !== null) out.push(found);
  }

  const caches = "/Library/Caches";
  const removable: string[] = [];
  let bytes = 0;
  let newest: number | null = null;
  for (const child of sys.children(caches)) {
    if (sys.isFlagProtected(child.path)) continue;
    const measured = s.measure(child.path);
    bytes += measured.bytes;
    if (measured.newest !== null) {
      if (newest === null || measured.newest > newest) newest = measured.newest;
    }
    removable.push(child.path);
  }
  if (removable.length > 0 && bytes >= 10 * MB) {
    let script = "rm -rf";
    for (const p of removable) script += " " + proc.quote(p);
    out.push(item({
      id: "sys-library-caches",
      category: "system",
      name: "System-wide caches",
      detail: "/Library/Caches. The daemons that own them rebuild them.",
      size: bytes,
      safety: "safe",
      action: { kind: "privileged", script },
      reveal: caches,
      modified: newest,
    }));
  }

  for (const entry of sys.subdirectories("/Library/Application Support")) {
    const name = nameOf(entry);
    const found = s.dirItem(
      `sys-app-support-${name}`,
      "system",
      `System app data: ${name}`,
      "/Library/Application Support, shared by every user. Prefer the app's own uninstaller.",
      entry,
      "review",
      { kind: "remove_paths", paths: [entry] },
      200 * MB,
    );
    if (found !== null) out.push(found);
  }

  // Redundant only when an Xcode is installed and is the selected
  // developer directory.
  const tools = "/Library/Developer/CommandLineTools";
  let hasXcode = false;
  for (const app of apps) {
    const name = nameOf(app);
    if (name.startsWith("Xcode") && name.endsWith(".app")) {
      hasXcode = true;
      break;
    }
  }
  const active = s.env.developerDir;
  if (active !== null) {
    if (active.startsWith(tools)) hasXcode = false;
  } else {
    hasXcode = false;
  }
  const clt = s.dirItem(
    "sys-clt",
    "system",
    "Command Line Tools",
    hasXcode
      ? "Xcode is installed and already provides these tools. `xcode-select --install` brings them back."
      : "Compilers and SDKs for the terminal. Needed while Xcode is not installed.",
    tools,
    hasXcode ? "review" : "manual",
    hasXcode
      ? { kind: "privileged", script: "rm -rf /Library/Developer/CommandLineTools" }
      : { kind: "manual", text: "Keep them, or remove with:\nsudo rm -rf /Library/Developer/CommandLineTools" },
    1,
  );
  if (clt !== null) out.push(clt);
  const cryptex = s.dirItem(
    "sys-cryptex",
    "system",
    "macOS cryptexes",
    "Sealed system components (Safari, dyld caches) under /private/var/run. Part of macOS.",
    "/private/var/run/com.apple.security.cryptexd",
    "manual",
    { kind: "manual", text: "Managed by macOS. It cannot be removed." },
    100 * MB,
  );
  if (cryptex !== null) out.push(cryptex);
  out.push(item({
    id: "sys-spotlight",
    category: "system",
    name: "Spotlight index",
    detail: "/.Spotlight-V100 is readable only by root, so its size is unknown. Rebuilding drops stale entries.",
    size: null,
    safety: "manual",
    action: { kind: "manual", text: "sudo mdutil -E /" },
  }));
  const vm = s.dirItem(
    "sys-vm",
    "system",
    "Swap and sleep image",
    "Managed by the kernel. It shrinks after a restart.",
    "/private/var/vm",
    "manual",
    {
      kind: "manual",
      text: "Restart the Mac. To drop the sleep image for good:\nsudo pmset -a hibernatemode 0\nsudo rm /private/var/vm/sleepimage",
    },
    100 * MB,
  );
  if (vm !== null) out.push(vm);
}
