// Runs a scan: every probe on its own worker thread (several wait on child
// processes, which must not hold the others), then the catch-all with
// everything they claimed. The walker pool is native and shared by every
// thread, so the catch-all reuses each total a probe measured.
import { Worker, parentPort, workerData } from "node:worker_threads";
import { type Item, claimedPaths } from "./item.ts";
import { type Event, type Options, runBatch } from "./reclaim.ts";
import { largeFolders, registry } from "./probes/index.ts";
import { type Env, Scan, trace } from "./scan.ts";
import * as sys from "./sys.ts";

type Job =
  | { role: "scan"; env: Env; only: string | null }
  | { role: "reclaim"; items: Item[]; options: Options };

type ScanMessage =
  | { kind: "batch"; items: Item[]; finished: number; total: number }
  | { kind: "catchall" }
  | { kind: "done"; items: Item[] };

type ReclaimMessage = { kind: "event"; event: Event } | { kind: "end" };

export interface Progress {
  /** One probe finished with these items. */
  onBatch?: (items: Item[], finished: number, total: number) => void;
  /** Every probe is done; the catch-all walk has started. */
  onCatchAll?: () => void;
}

function runScanSync(env: Env, progress: Progress, only: string | null): Item[] {
  sys.prepare();
  sys.forgetMeasured();
  const s = new Scan(env);
  const entries = registry.filter((e) => only === null || e.name === only);
  const all: Item[] = [];
  let finished = 0;
  for (const e of entries) {
    const started = sys.monotonicMs();
    const items = e.run(s);
    trace(e.name, started);
    finished++;
    progress.onBatch?.(items, finished, entries.length);
    for (const i of items) all.push(i);
  }
  if (only !== null) {
    sys.forgetMeasured();
    return all;
  }
  progress.onCatchAll?.();
  const claimed = new Set<string>();
  for (const i of all) for (const p of claimedPaths(i)) claimed.add(p);
  const started = sys.monotonicMs();
  for (const i of largeFolders(s, claimed)) all.push(i);
  trace("catch-all", started);
  sys.forgetMeasured();
  return all;
}

/** The body of a worker thread. */
export function workerMain(): void {
  const job = workerData as Job;
  if (job.role === "reclaim") {
    runBatch(job.items, job.options, (event: Event) => {
      const m: ReclaimMessage = { kind: "event", event };
      parentPort!.postMessage(m);
    });
    const end: ReclaimMessage = { kind: "end" };
    parentPort!.postMessage(end);
    return;
  }
  const all = runScanSync(
    job.env,
    {
      onBatch: (items: Item[], finished: number, total: number) => {
        const m: ScanMessage = { kind: "batch", items, finished, total };
        parentPort!.postMessage(m);
      },
      onCatchAll: () => {
        const m: ScanMessage = { kind: "catchall" };
        parentPort!.postMessage(m);
      },
    },
    job.only,
  );
  const done: ScanMessage = { kind: "done", items: all };
  parentPort!.postMessage(done);
}

/**
 * Runs a delete batch off the main thread, so a slow `rm` or the
 * administrator prompt never freezes the menu bar. Events arrive in order.
 */
export function reclaim(items: Item[], options: Options, onEvent: (e: Event) => void): Promise<void> {
  return new Promise((resolve) => {
    const job: Job = { role: "reclaim", items, options };
    const w = new Worker(new URL("./worker.ts", import.meta.url), { workerData: job });
    let ended = false;
    w.on("message", (m: ReclaimMessage) => {
      if (m.kind === "event") onEvent(m.event);
      else {
        ended = true;
        resolve();
      }
    });
    w.on("error", (e: Error) => {
      onEvent({ kind: "failed", ids: items.map((i) => i.id), message: `The delete stopped: ${e.message}` });
      if (!ended) resolve();
    });
    w.on("exit", () => {
      if (!ended) resolve();
    });
  });
}

/** Everything a scan finds. `only` runs one probe and skips the catch-all. */
export async function scan(env: Env, progress: Progress = {}, only: string | null = null): Promise<Item[]> {
  if (progress.onBatch === undefined && progress.onCatchAll === undefined) {
    return runScanSync(env, progress, only);
  }
  return new Promise((resolve) => {
    const job: Job = { role: "scan", env, only };
    const w = new Worker(new URL("./worker.ts", import.meta.url), { workerData: job });
    let settled = false;
    w.on("message", (m: ScanMessage) => {
      if (m.kind === "batch") progress.onBatch?.(m.items, m.finished, m.total);
      else if (m.kind === "catchall") progress.onCatchAll?.();
      else {
        settled = true;
        resolve(m.items);
      }
    });
    w.on("error", (e: Error) => {
      console.error(`sysdata: scan failed: ${e.message}`);
      if (!settled) resolve([]);
    });
    w.on("exit", () => {
      if (!settled) resolve([]);
    });
  });
}
