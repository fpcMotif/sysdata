// Fixed sample items for `--fixture` and the tests. The paths do not exist,
// and fixture mode never touches the disk.
import type { Action, Category, Item, Safety } from "./item.ts";

const MB = 1_000_000;
const at = (id: string) => `/tmp/sysdata-fixture/${id}`;

function row(id: string, category: Category, name: string, detail: string, bytes: number, safety: Safety,
  action: Action, idle: number, now: number): Item {
  return { id, category, name, detail, size: bytes, safety, action, reveal: at(id), modified: now - idle * 86_400, alsoClaims: [] };
}

export function items(now: number): Item[] {
  const empty = (id: string): Action => ({ kind: "empty_directories", dirs: [at(id)] });
  const rm = (id: string): Action => ({ kind: "remove_paths", paths: [at(id)] });
  return [
    row("pkg-npm", "packages", "npm cache", "Package tarballs and their metadata.", 33_600_000, "safe", empty("pkg-npm"), 2, now),
    row("pkg-cargo", "packages", "Cargo registry", "Crate sources and downloaded archives.", 1_526 * MB, "safe", empty("pkg-cargo"), 1, now),
    row("tool-hidden-.local", "tools", "Hidden folder .local", "Not one this app recognises. Usually a tool's data or cache; check what made it before deleting.", 1_600 * MB, "review", rm("tool-hidden-.local"), 0, now),
    row("tool-.codex", "tools", "Codex CLI data", "Sessions and caches.", 1_300 * MB, "review", rm("tool-.codex"), 3, now),
    row("tool-.rustup/toolchains", "tools", "Rust toolchains", "`rustup toolchain install` brings one back.", 622_100_000, "review", rm("tool-.rustup/toolchains"), 40, now),
    row("tool-cache-hyperframes", "tools", "Cache: hyperframes", "An entry in ~/.cache. Tools rebuild their caches on demand.", 202 * MB, "safe", rm("tool-cache-hyperframes"), 90, now),
    row("xcode-DerivedData", "xcode", "DerivedData", "Build products and indexes. Xcode rebuilds them on the next build.", 4_200 * MB, "safe", empty("xcode-DerivedData"), 20, now),
    row("log-unified", "logs", "Unified log store", "The persisted system log. Cleared with `log erase --all`.", 924_600_000, "safe", { kind: "privileged", script: "log erase --all" }, 0, now),
    row("pkg-homebrew-/opt/homebrew", "packages", "Homebrew installation", "/opt/homebrew: every formula and cask installed with brew.", 3_100 * MB, "manual", { kind: "manual", text: "brew leaves\nbrew autoremove" }, 5, now),
    row("project-demo/node_modules", "projects", "demo/node_modules", "~/devv/demo. Recreated by npm install.", 607 * MB, "review", rm("project-demo/node_modules"), 120, now),
  ];
}
