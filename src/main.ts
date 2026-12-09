// sysdata: what Finder calls System Data, explained and reclaimable, from
// the menu bar.
//
//   sysdata                  the menu bar item, click for the list
//   --window                 start with the list as a window
//   --fixture                the fixed sample list; nothing touches the disk
//   --json                   the whole inventory as JSON, largest first
//   --list                   the inventory as a table
//   --measure <path>         one folder's allocated size
//   --open <path>            reveal a path in Finder
import { App } from "./app.ts";
import * as fixture from "./fixture.ts";
import { type Item, bytesOf, categoryTitle, formatBytes, safetyLabel } from "./item.ts";
import { inventory } from "./json.ts";
import { scan } from "./runner.ts";
import { makeEnv } from "./scan.ts";
import * as sys from "./sys.ts";

const usage = `sysdata: what Finder calls System Data, explained and reclaimable.
  sysdata                the menu bar item, click for the list
  --window               start with the list as a window
  --fixture              the fixed sample list
  --json                 the whole inventory as JSON
  --list                 the inventory as a table
  --mem                  print scan memory footprint, peak, RSS, and duration
  --measure <path>       one folder's allocated size
  --open <path>          reveal a path in Finder
`;

type Mode = "menubar" | "window" | "json" | "list" | "mem";

function formatMb(bytes: number): string {
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

function formatMemLine(m: sys.MemInfo, elapsedMs: number, count: number): string {
  return `memory  footprint=${formatMb(m.footprint)}  peak=${formatMb(m.peak)}  rss=${formatMb(m.rss)}  items=${count}  time=${Math.round(elapsedMs)}ms`;
}

async function report(mode: Mode, useFixture: boolean, only: string | null, showMem: boolean): Promise<void> {
  const t0 = sys.monotonicMs();
  const now = sys.now();
  const space: sys.DiskSpace = useFixture ? { free: 212_000_000_000, capacity: 994_000_000_000, purgeable: 0 } : sys.diskSpace();
  const items: Item[] = useFixture ? fixture.items(now) : await scan(makeEnv(true), {}, only);
  const elapsed = sys.monotonicMs() - t0;
  const mem = sys.memInfo();
  if (mode === "mem") {
    console.log(formatMemLine(mem, elapsed, items.length));
    return;
  }
  if (mode === "json") {
    console.log(inventory(items, space, now));
    if (showMem) process.stderr.write(`${formatMemLine(mem, elapsed, items.length)}\n`);
    return;
  }
  let total = 0;
  for (const i of items) total += bytesOf(i);
  const lines = [`System Data found ${formatBytes(total)}`];
  for (const i of items) {
    const size = i.size === null ? "—        " : formatBytes(i.size);
    lines.push(`${size}  ${categoryTitle(i.category)}  ${i.name}  ${safetyLabel(i.safety)}`);
  }
  if (showMem) lines.push(formatMemLine(mem, elapsed, items.length));
  console.log(lines.join("\n"));
}

async function main(): Promise<void> {
  const args = process.argv.slice(2);
  let mode: Mode = "menubar";
  let useFixture = false;
  let pin = false;
  let showMem = false;
  let only: string | null = null;
  for (let i = 0; i < args.length; i++) {
    const a = args[i];
    if (a === "--json") mode = "json";
    else if (a === "--list") mode = "list";
    else if (a === "--mem") {
      showMem = true;
      if (mode === "menubar") mode = "mem";
    } else if (a === "--window") mode = "window";
    else if (a === "--pin") pin = true;
    else if (a === "--fixture") useFixture = true;
    else if (a === "--only" && i + 1 < args.length) only = args[++i];
    else if (a === "--measure" && i + 1 < args.length) {
      sys.prepare();
      const m = sys.measure(args[++i]);
      console.log(`${m.bytes} bytes on disk (${formatBytes(m.bytes)})`);
      return;
    } else if (a === "--open" && i + 1 < args.length) {
      sys.reveal(args[++i]);
      return;
    } else if (a === "--help" || a === "-h") {
      process.stdout.write(usage);
      return;
    }
  }
  if (mode === "json" || mode === "list" || mode === "mem") return report(mode, useFixture, only, showMem);
  new App(useFixture).run(mode === "window" || pin);
}

void main();
