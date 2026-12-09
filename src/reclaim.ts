// Every filesystem change the app makes goes through here. A path must pass
// the guard before anything touches it. Review items go to the Trash, and
// if the Trash refuses them they are reported, never deleted outright in
// its place.
import * as guard from "./guard.ts";
import { type Action, type Item, bytesOf, commandLine } from "./item.ts";
import * as proc from "./proc.ts";
import * as sys from "./sys.ts";

export type Failure =
  | { kind: "cancelled" }
  /** A run nobody is watching may not raise a password prompt. */
  | { kind: "needs_admin" }
  | { kind: "refused"; message: string }
  | { kind: "failed"; message: string };

export function failureMessage(f: Failure): string {
  switch (f.kind) {
    case "cancelled":
      return "Cancelled at the administrator prompt.";
    case "needs_admin":
      return "It needs an administrator password, so it was left for you to delete from the list.";
    default:
      return f.message;
  }
}

export interface Options {
  home: string;
  /** Also send Safe items to the Trash, so a delete can be undone. */
  safeToTrash: boolean;
  allowAdmin: boolean;
}

/** `trashed`: something went to the Trash rather than being deleted. */
export type Result = { ok: true; trashed: boolean } | { ok: false; failure: Failure };

const done = (trashed: boolean): Result => ({ ok: true, trashed });
const fail = (failure: Failure): Result => ({ ok: false, failure });

function refused(path: string, why: string): Result {
  return fail({ kind: "refused", message: `Refused ${path}: ${why}.` });
}

/** Runs one action. */
export function perform(action: Action, toTrash: boolean, options: Options): Result {
  switch (action.kind) {
    case "remove_paths":
      return remove(action.paths, toTrash, options);
    case "empty_directories": {
      let trashed = false;
      for (const dir of action.dirs) {
        if (!sys.exists(dir)) continue;
        if (sys.isSymlink(dir)) {
          return fail({ kind: "refused", message: `Refused ${dir}: it is a symlink, and emptying it would reach elsewhere.` });
        }
        const r = remove(sys.children(dir).map((c) => c.path), toTrash, options);
        if (!r.ok) return r;
        trashed = trashed || r.trashed;
      }
      return done(trashed);
    }
    case "prune_older_than": {
      const refusal = guard.check(action.dir, options.home);
      if (refusal !== null) return refused(action.dir, guard.describe(refusal));
      prune(action.dir, action.days);
      return done(false);
    }
    case "command": {
      const line = commandLine(action.program, action.args);
      const out = proc.run(action.program, action.args, true, proc.cleanTimeoutMs);
      if (proc.ok(out)) return done(false);
      return fail({ kind: "failed", message: proc.describeFailure(line, out) });
    }
    case "privileged":
      return privileged(action.script, options);
    case "shutdown_simulators":
      proc.run("/usr/bin/xcrun", ["simctl", "shutdown", "all"], true, proc.probeTimeoutMs);
      return done(false);
    case "erase_simulator": {
      const udid = action.udid;
      // A booted device refuses to erase; shut it down and retry once.
      proc.run("/usr/bin/xcrun", ["simctl", "shutdown", udid], true, proc.cleanTimeoutMs);
      let out = proc.run("/usr/bin/xcrun", ["simctl", "erase", udid], true, proc.cleanTimeoutMs);
      if (!proc.ok(out)) {
        proc.run("/usr/bin/xcrun", ["simctl", "shutdown", "all"], true, proc.cleanTimeoutMs);
        out = proc.run("/usr/bin/xcrun", ["simctl", "erase", udid], true, proc.cleanTimeoutMs);
      }
      if (proc.ok(out)) return done(false);
      if (out.text.includes("Booted")) {
        return fail({ kind: "failed", message: "The simulator is still running. Quit Simulator and Xcode, then try again." });
      }
      return fail({ kind: "failed", message: proc.describeFailure(`xcrun simctl erase ${udid}`, out) });
    }
    case "steps": {
      let trashed = false;
      for (const step of action.steps) {
        const r = perform(step, toTrash, options);
        if (!r.ok) return r;
        trashed = trashed || r.trashed;
      }
      return done(trashed);
    }
    case "manual":
      return done(false);
  }
}

function privileged(script: string, options: Options): Result {
  if (!options.allowAdmin) return fail({ kind: "needs_admin" });
  const out = proc.runPrivileged(script);
  if (proc.ok(out)) return done(false);
  if (proc.wasCancelled(out.text)) return fail({ kind: "cancelled" });
  return fail({ kind: "failed", message: proc.describeFailure(script, out) });
}

function remove(paths: string[], toTrash: boolean, options: Options): Result {
  const present = paths.filter((p) => sys.lexists(p));
  // Every path is screened before any is touched.
  for (const path of present) {
    const refusal = guard.check(path, options.home);
    if (refusal !== null) return refused(path, guard.describe(refusal));
  }
  const asRoot: string[] = [];
  let trashed = false;
  for (const path of present) {
    if (sys.needsRoot(path)) {
      asRoot.push(path);
    } else if (toTrash) {
      if (!sys.trash(path)) {
        return fail({ kind: "failed", message: `${path} could not go to the Trash, so it was left in place.` });
      }
      trashed = true;
    } else if (sys.removeTree(path) !== 0) {
      asRoot.push(path);
    }
  }
  if (asRoot.length > 0) {
    if (toTrash) {
      return fail({
        kind: "failed",
        message: `${asRoot[0]} belongs to another user and cannot go to your Trash, so it was left in place.`,
      });
    }
    const r = privileged(["rm -rf", ...asRoot.map(proc.quote)].join(" "), options);
    if (!r.ok) return r;
  }
  return done(trashed);
}

function depth(path: string): number {
  return path.split("/").filter((s) => s.length > 0).length;
}

/**
 * Deletes regular files not modified for `days`, then only the folders this
 * pass emptied. Sockets, pipes and links are never touched: running apps
 * keep live ones in these folders, and they hold no data.
 */
export function prune(dir: string, days: number): void {
  const cutoff = sys.now() - days * 86_400;
  const emptied = new Set<string>();
  const queue = [dir];
  while (queue.length > 0) {
    const current = queue.pop()!;
    for (const child of sys.children(current)) {
      if (child.kind === "dir") queue.push(child.path);
      else if (child.kind === "file" && child.modified <= cutoff && sys.unlink(child.path) === 0) emptied.add(current);
    }
  }
  // Deepest first, so a parent holding only an emptied folder goes too.
  const candidates = [...emptied];
  while (candidates.length > 0) {
    let best = 0;
    for (let i = 1; i < candidates.length; i++) if (depth(candidates[i]) > depth(candidates[best])) best = i;
    const deepest = candidates.splice(best, 1)[0];
    if (deepest === dir || !sys.isWithin(deepest, dir)) continue;
    // rmdir refuses a folder that still holds anything.
    if (sys.rmdir(deepest) !== 0) continue;
    const parent = sys.dirName(deepest);
    if (parent !== null && !candidates.includes(parent)) candidates.push(parent);
  }
}

export type Event =
  | { kind: "busy"; ids: string[] }
  /** `freed`: what the disk gained, or the item's size when the disk under-reports it; zero for the Trash. */
  | { kind: "done"; ids: string[]; trashed: boolean; freed: number }
  | { kind: "failed"; ids: string[]; message: string }
  /** The person dismissed the password prompt; these were left alone. */
  | { kind: "stopped"; deleted: number; remaining: string[] };

/** Review items go to the Trash; Safe items are deleted unless asked otherwise. */
export function goesToTrash(item: Item, safeToTrash: boolean): boolean {
  if (item.category === "trash") return false;
  if (item.safety === "review") return true;
  if (item.safety === "safe") return safeToTrash;
  return false;
}

/**
 * What the disk gained, or the items' total size when the disk under-reports
 * it. A trashed item is renamed on the same volume; crediting its size would
 * claim room the disk does not have.
 */
function freed(after: number, before: number, trashed: boolean, items: Item[]): number {
  const gained = Math.max(0, after - before);
  if (trashed) return gained;
  let expected = 0;
  for (const i of items) expected += bytesOf(i);
  return Math.max(gained, expected);
}

const marker = "SYSDATA_FAILED:";

/** Each script in its own subshell, its failure noted by position. */
export function combinedScript(scripts: string[]): string {
  let out = "failed=''";
  scripts.forEach((s, n) => {
    out += ` ; ( ${s} ) || failed="$failed ${n}"`;
  });
  return out + ` ; [ -z "$failed" ] || { echo "${marker}$failed" >&2; exit 1; }`;
}

/** Positions the combined script reported as failed, or null when it never got that far. */
export function failedIndices(output: string): number[] | null {
  const at = output.indexOf(marker);
  if (at < 0) return null;
  let rest = output.slice(at + marker.length);
  const cut = rest.search(/[\n\r"]/);
  if (cut >= 0) rest = rest.slice(0, cut);
  const found: number[] = [];
  for (const word of rest.split(/[ \t]+/)) if (/^\d+$/.test(word)) found.push(Number(word));
  return found.length > 0 ? found : null;
}

export function withoutMarker(text: string): string {
  return text
    .split("\n")
    .filter((l) => !l.includes(marker))
    .join("\n")
    .trim();
}

/** Runs a batch in order. Several administrator scripts share one prompt. */
export function runBatch(items: Item[], options: Options, report: (e: Event) => void): void {
  const scripts: Item[] = [];
  let direct: Item[] = [];
  for (const i of items) {
    if (i.action.kind === "manual") continue;
    (i.action.kind === "privileged" ? scripts : direct).push(i);
  }
  if (scripts.length === 1 || !options.allowAdmin) {
    direct = [...scripts, ...direct];
  } else if (scripts.length > 1) {
    const ids = scripts.map((i) => i.id);
    report({ kind: "busy", ids });
    const before = sys.diskSpace().free;
    const bodies = scripts.map((i) => (i.action.kind === "privileged" ? i.action.script : "true"));
    const r = privileged(combinedScript(bodies), options);
    if (r.ok) {
      report({ kind: "done", ids, trashed: false, freed: freed(sys.diskSpace().free, before, false, scripts) });
    } else if (r.failure.kind === "cancelled") {
      report({ kind: "stopped", deleted: 0, remaining: [...ids, ...direct.map((i) => i.id)] });
      return;
    } else {
      const message = failureMessage(r.failure);
      const failed = new Set(failedIndices(message) ?? scripts.map((_, n) => n));
      const good = scripts.filter((_, n) => !failed.has(n));
      if (good.length > 0) {
        report({ kind: "done", ids: good.map((i) => i.id), trashed: false, freed: freed(sys.diskSpace().free, before, false, good) });
      }
      report({ kind: "failed", ids: scripts.filter((_, n) => failed.has(n)).map((i) => i.id), message: withoutMarker(message) });
    }
  }
  for (let index = 0; index < direct.length; index++) {
    const item = direct[index];
    report({ kind: "busy", ids: [item.id] });
    const before = sys.diskSpace().free;
    const r = perform(item.action, goesToTrash(item, options.safeToTrash), options);
    if (r.ok) {
      report({ kind: "done", ids: [item.id], trashed: r.trashed, freed: freed(sys.diskSpace().free, before, r.trashed, [item]) });
    } else if (r.failure.kind === "cancelled") {
      report({ kind: "stopped", deleted: index, remaining: direct.slice(index).map((i) => i.id) });
      return;
    } else {
      report({ kind: "failed", ids: [item.id], message: `${item.name}: ${failureMessage(r.failure)}` });
    }
  }
}
