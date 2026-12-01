// Developer tool folders hidden in the home folder: the ones with names
// this app knows, then any other hidden or `~/.cache` folder over 100 MB.
import { type Action, type Item, bySize } from "../item.ts";
import type { Safety } from "../item.ts";
import { type Scan, nameOf } from "../scan.ts";
import { MB, subdirectories } from "../sys.ts";

interface Tool {
  program: string;
  args: string[];
}

interface Known {
  path: string;
  name: string;
  detail: string;
  safety: Safety;
  tool: Tool | null;
}

const known: Known[] = [
  { path: ".ollama/models", name: "Ollama models", detail: "Downloaded model weights. `ollama pull` fetches them again.", safety: "review", tool: null },
  { path: ".cache/huggingface", name: "Hugging Face cache", detail: "Downloaded models and datasets.", safety: "review", tool: null },
  { path: ".cache/torch", name: "PyTorch cache", detail: "Downloaded model weights.", safety: "review", tool: null },
  { path: ".lmstudio", name: "LM Studio models", detail: "Downloaded model weights.", safety: "review", tool: null },
  { path: ".nvm/versions", name: "nvm Node versions", detail: "Every Node.js installed with nvm. `nvm install` brings one back.", safety: "review", tool: null },
  { path: ".rustup/toolchains", name: "Rust toolchains", detail: "`rustup toolchain install` brings one back.", safety: "review", tool: null },
  { path: ".pyenv/versions", name: "pyenv Python versions", detail: "`pyenv install` brings one back.", safety: "review", tool: null },
  { path: ".rbenv/versions", name: "rbenv Ruby versions", detail: "`rbenv install` brings one back.", safety: "review", tool: null },
  { path: ".sdkman/candidates", name: "SDKMAN toolchains", detail: "`sdk install` brings one back.", safety: "review", tool: null },
  { path: ".local/share/mise/installs", name: "mise tool versions", detail: "Every tool version mise installed. `mise install` fetches them again.", safety: "review", tool: null },
  { path: ".local/share/uv/python", name: "uv Python versions", detail: "Interpreters uv downloaded. `uv python install` fetches them again.", safety: "review", tool: null },
  { path: ".local/share/uv/tools", name: "uv tools", detail: "Tools installed with `uv tool install`.", safety: "review", tool: null },
  { path: "miniconda3", name: "Miniconda", detail: "Conda environments and packages.", safety: "review", tool: null },
  { path: "anaconda3", name: "Anaconda", detail: "Conda environments and packages.", safety: "review", tool: null },
  { path: ".conda/pkgs", name: "Conda package cache", detail: "Downloaded packages.", safety: "safe", tool: { program: "conda", args: ["clean", "--all", "-y"] } },
  { path: ".m2/repository", name: "Maven repository", detail: "Downloaded jars, fetched again on the next build.", safety: "safe", tool: null },
  { path: ".ivy2", name: "Ivy cache", detail: "Downloaded jars for sbt.", safety: "safe", tool: null },
  { path: ".cocoapods/repos", name: "CocoaPods specs repos", detail: "`pod setup` rebuilds them.", safety: "safe", tool: null },
  { path: ".gradle/wrapper/dists", name: "Gradle distributions", detail: "Downloaded Gradle versions.", safety: "safe", tool: null },
  { path: ".android/cache", name: "Android SDK download cache", detail: "Downloaded again on demand.", safety: "safe", tool: null },
  { path: "go/pkg/mod", name: "Go module cache", detail: "Downloaded modules.", safety: "safe", tool: { program: "go", args: ["clean", "-modcache"] } },
  { path: ".cargo/git", name: "Cargo git checkouts", detail: "Git dependencies Cargo checked out, fetched again on the next build.", safety: "safe", tool: null },
  { path: ".bun/install/cache", name: "Bun cache", detail: "Package tarballs.", safety: "safe", tool: null },
  { path: ".npm/_npx", name: "npx cache", detail: "Packages npx fetched to run once. npx fetches them again.", safety: "safe", tool: null },
  { path: ".deno", name: "Deno cache", detail: "Cached modules.", safety: "safe", tool: null },
  { path: ".moon", name: "moon toolchain", detail: "Tools moonrepo downloaded. moon installs them again on demand.", safety: "review", tool: null },
  { path: ".vscode/extensions", name: "VS Code extensions", detail: "Installed extensions. The marketplace reinstalls them.", safety: "review", tool: null },
  { path: ".cursor/extensions", name: "Cursor extensions", detail: "Installed extensions.", safety: "review", tool: null },
  { path: ".antigravity-ide/extensions", name: "Antigravity extensions", detail: "Installed extensions. The marketplace reinstalls them.", safety: "review", tool: null },
  { path: ".docker", name: "Docker CLI data", detail: "Contexts and build history, not images.", safety: "review", tool: null },
  { path: ".orbstack", name: "OrbStack data", detail: "Virtual machines and containers.", safety: "review", tool: null },
  { path: ".lima", name: "Lima virtual machines", detail: "Virtual machine disks.", safety: "review", tool: null },
  { path: ".colima", name: "Colima virtual machine", detail: "A virtual machine disk.", safety: "review", tool: null },
  { path: ".claude", name: "Claude Code data", detail: "Session transcripts, memory, plugins and caches. Deleting it loses history.", safety: "review", tool: null },
  { path: ".codex", name: "Codex CLI data", detail: "Sessions and caches.", safety: "review", tool: null },
  { path: ".grok", name: "Grok CLI data", detail: "Sessions, settings and caches. Deleting it loses history.", safety: "review", tool: null },
  { path: ".copilot", name: "GitHub Copilot CLI data", detail: "Sessions, settings and caches. Deleting it signs you out.", safety: "review", tool: null },
  { path: ".kilo", name: "Kilo Code data", detail: "Sessions, settings and caches. Deleting it loses history.", safety: "review", tool: null },
  { path: ".gemini", name: "Gemini CLI data", detail: "Settings and IDE support files.", safety: "review", tool: null },
  { path: ".factory", name: "Factory CLI data", detail: "Sessions, settings and caches. Deleting it loses history.", safety: "review", tool: null },
];

/** Top-level dot-folders another probe already reports. */
const coveredTop = [".npm", ".cargo", ".Trash", ".android", ".gradle", ".cache"];
const coveredCache = ["uv", "huggingface", "torch"];
const hiddenThreshold = 100 * MB;

export function probe(s: Scan): Item[] {
  const out: Item[] = [];
  const claimedTop = new Set<string>(coveredTop);
  const claimedCache = new Set<string>(coveredCache);
  for (const entry of known) {
    const parts = entry.path.split("/");
    const top = parts[0];
    claimedTop.add(top);
    if (top === ".cache" && parts.length > 1) claimedCache.add(parts[1]);
    const path = s.at(entry.path);
    let action: Action;
    const program = findTool(s, entry.tool);
    if (program !== null) {
      action = { kind: "command", program, args: entry.tool!.args };
    } else {
      action = { kind: "remove_paths", paths: [path] };
    }
    const found = s.dirItem(`tool-${entry.path}`, "tools", entry.name, entry.detail, path, entry.safety, action, 10 * MB);
    if (found !== null) out.push(found);
  }

  // Any other hidden folder over 100 MB: usually a tool's data or cache.
  for (const folder of subdirectories(s.env.home)) {
    const name = nameOf(folder);
    if (!name.startsWith(".")) continue;
    if (claimedTop.has(name)) continue;
    const found = s.dirItem(
      `tool-hidden-${name}`,
      "tools",
      `Hidden folder ${name}`,
      "Not one this app recognises. Usually a tool's data or cache; check what made it before deleting.",
      folder,
      "review",
      { kind: "remove_paths", paths: [folder] },
      hiddenThreshold,
    );
    if (found !== null) out.push(found);
  }

  // Anything else in ~/.cache.
  for (const folder of subdirectories(s.at(".cache"))) {
    const name = nameOf(folder);
    if (claimedCache.has(name)) continue;
    const found = s.dirItem(
      `tool-cache-${name}`,
      "tools",
      `Cache: ${name}`,
      "An entry in ~/.cache. Tools rebuild their caches on demand.",
      folder,
      "safe",
      { kind: "remove_paths", paths: [folder] },
      hiddenThreshold,
    );
    if (found !== null) out.push(found);
  }
  out.sort(bySize);
  return out;
}

/** A tool's absolute path, found the way a login shell would, or null. */
function findTool(s: Scan, tool: Tool | null): string | null {
  if (tool === null) return null;
  return s.which(tool.program);
}
