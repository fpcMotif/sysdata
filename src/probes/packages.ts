// Package-manager download caches. Each is refilled on demand, and the
// tool's own clean command runs when it is installed, so its bookkeeping
// stays right.
import { type Action, type Item, bySize } from "../item.ts";
import type { Safety } from "../item.ts";
import type { Scan } from "../scan.ts";
import * as proc from "../proc.ts";
import { exists, MB } from "../sys.ts";

interface Tool {
  program: string;
  args: string[];
}

interface Cache {
  id: string;
  name: string;
  relative: string;
  tool: Tool | null;
  detail: string;
  safety: Safety;
}

const caches: Cache[] = [
  { id: "brew", name: "Homebrew downloads", relative: "Library/Caches/Homebrew", tool: { program: "brew", args: ["cleanup", "--prune=all", "-s"] }, detail: "Downloaded bottles and source archives.", safety: "safe" },
  { id: "npm", name: "npm cache", relative: ".npm/_cacache", tool: { program: "npm", args: ["cache", "clean", "--force"] }, detail: "Package tarballs and their metadata.", safety: "safe" },
  { id: "yarn", name: "Yarn cache", relative: "Library/Caches/Yarn", tool: { program: "yarn", args: ["cache", "clean"] }, detail: "Package tarballs.", safety: "safe" },
  { id: "pip", name: "pip cache", relative: "Library/Caches/pip", tool: { program: "pip3", args: ["cache", "purge"] }, detail: "Wheels and the HTTP cache.", safety: "safe" },
  { id: "uv", name: "uv cache", relative: ".cache/uv", tool: { program: "uv", args: ["cache", "clean"] }, detail: "Python wheels, sources and interpreters.", safety: "safe" },
  { id: "pods", name: "CocoaPods cache", relative: "Library/Caches/CocoaPods", tool: { program: "pod", args: ["cache", "clean", "--all"] }, detail: "Pod specs and sources.", safety: "safe" },
  { id: "gradle", name: "Gradle caches", relative: ".gradle/caches", tool: null, detail: "Dependency jars and the build cache. Downloaded again on the next build.", safety: "safe" },
  { id: "cargo", name: "Cargo registry", relative: ".cargo/registry", tool: null, detail: "Crate sources and downloaded archives.", safety: "safe" },
  { id: "swiftpm", name: "SwiftPM cache", relative: "Library/Caches/org.swift.swiftpm", tool: null, detail: "Package repository clones.", safety: "safe" },
  { id: "go", name: "Go build cache", relative: "Library/Caches/go-build", tool: null, detail: "Compiled Go packages.", safety: "safe" },
  { id: "cypress", name: "Cypress binaries", relative: "Library/Caches/Cypress", tool: null, detail: "Downloaded Cypress versions.", safety: "safe" },
  { id: "playwright", name: "Playwright browsers", relative: "Library/Caches/ms-playwright", tool: null, detail: "Downloaded browser builds. `playwright install` fetches them again.", safety: "safe" },
];

export function probe(s: Scan): Item[] {
  const out: Item[] = [];
  // uvx programs (MCP servers among them) hold uv's cache lock for hours.
  // Cleaning would wait on them and remove the environments they run from.
  const runningUv = s.env.system ? countRunningUv() : 0;
  for (const c of caches) {
    const path = s.at(c.relative);
    let safety = c.safety;
    let detail = c.detail;
    let action: Action;
    if (c.id === "uv" && runningUv > 0) {
      safety = "manual";
      detail = `${runningUv} uv process${runningUv === 1 ? " is" : "es are"} running, such as tools started with uvx. They hold this cache; quit them first.`;
      action = { kind: "manual", text: "# Quit the programs started with uvx first, then:\nuv cache clean" };
    } else {
      const program = findTool(s, c.tool);
      if (program !== null) {
        action = { kind: "command", program, args: c.tool!.args };
      } else {
        action = { kind: "empty_directories", dirs: [path] };
      }
    }
    const found = s.dirItem(`pkg-${c.id}`, "packages", c.name, detail, path, safety, action, MB);
    if (found !== null) out.push(found);
  }

  // Only pnpm knows where a custom store lives, and an uninstalled pnpm
  // leaves its store with nothing referencing it.
  pnpm(s, out);

  if (s.env.system) {
    // The whole prefix: formulae also install into share/ and lib/,
    // casks into Caskroom.
    for (const prefix of ["/opt/homebrew", "/usr/local"]) {
      if (!exists(`${prefix}/bin/brew`)) continue;
      const found = s.dirItem(
        `pkg-homebrew-${prefix}`,
        "packages",
        "Homebrew installation",
        `${prefix}: every formula and cask installed with brew. Remove what you no longer use.`,
        prefix,
        "manual",
        {
          kind: "manual",
          text: "brew leaves            # formulae you asked for\nbrew list --cask\nbrew uninstall <formula>\nbrew uninstall --cask <name>\nbrew autoremove",
        },
        100 * MB,
      );
      if (found !== null) out.push(found);
    }
  }
  out.sort(bySize);
  return out;
}

function pnpm(s: Scan, out: Item[]): void {
  const found = s.which("pnpm");
  if (found !== null) {
    const raw = proc.probe(found, ["store", "path"]);
    if (raw === null) return;
    const path = raw.replace(/^[ \t\r\n]+|[ \t\r\n]+$/g, "");
    if (path.length === 0 || !exists(path)) return;
    const store = s.dirItem(
      "pkg-pnpm",
      "packages",
      "pnpm store",
      "Packages no project references any more, in the content-addressable store.",
      path,
      "safe",
      { kind: "command", program: found, args: ["store", "prune"] },
      MB,
    );
    if (store !== null) out.push(store);
    return;
  }
  for (const relative of ["Library/pnpm/store", ".local/share/pnpm/store", ".pnpm-store"]) {
    const path = s.at(relative);
    if (!exists(path)) continue;
    const store = s.dirItem(
      "pkg-pnpm",
      "packages",
      "pnpm store",
      "pnpm is not on this Mac, so nothing appears to use this store. A version manager may still run pnpm from elsewhere.",
      path,
      "review",
      { kind: "remove_paths", paths: [path] },
      MB,
    );
    if (store !== null) out.push(store);
    return;
  }
}

function countRunningUv(): number {
  const raw = proc.probe("/usr/bin/pgrep", ["-x", "uv"]);
  if (raw === null) return 0;
  let n = 0;
  for (const line of raw.split("\n")) {
    if (line.replace(/^[ \t\r]+|[ \t\r]+$/g, "").length > 0) n += 1;
  }
  return n;
}

/** A tool's absolute path, found the way a login shell would, or null. */
function findTool(s: Scan, tool: Tool | null): string | null {
  if (tool === null) return null;
  return s.which(tool.program);
}
