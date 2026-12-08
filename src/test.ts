// The test entry: ./build.sh src/test.ts build/test && ./build/test
// Pure logic, and where it is cheap the real thing: the walker against du,
// child processes against their deadlines, the guard on throwaway folders.
import * as fixture from "./fixture.ts";
import * as guard from "./guard.ts";
import { inventory } from "./json.ts";
import { Model } from "./model.ts";
import * as proc from "./proc.ts";
import * as reclaim from "./reclaim.ts";
import { type Action, type Item, actionPaths, bytesOf, bySize, claimedPaths, formatBytes, idleDays, idleLabel, isManual, matches, needsAdmin, plan } from "./item.ts";
import { Scan, abbreviate, extensionIs, item, stemOf } from "./scan.ts";
import * as sys from "./sys.ts";
import * as time from "./time.ts";

let ran = 0;
let failed = 0;

function eq<T>(actual: T, expected: T, label: string): void {
  ran++;
  if (actual !== expected) {
    failed++;
    console.log(`FAIL ${label}: expected ${JSON.stringify(expected)}, got ${JSON.stringify(actual)}`);
  }
}

function isTrue(value: boolean, label: string): void {
  ran++;
  if (!value) {
    failed++;
    console.log(`FAIL ${label}`);
  }
}

function section(name: string): void {
  console.log(`- ${name}`);
}

const options: reclaim.Options = { home: sys.home(), safeToTrash: false, allowAdmin: false };

function exitFailed(): void {
  // An uncaught throw is the nonzero exit; scriptc lowers no process.exit.
  console.log(`${failed} of ${ran} checks failed`);
  throw new Error(`${failed} of ${ran} checks failed`);
}

function main(): void {
  sys.prepare();
  const now = sys.now();
  const home = sys.home();
  const day = 86_400;

  section("sizes");
  eq(formatBytes(0), "0 bytes", "zero");
  eq(formatBytes(598), "598 bytes", "bytes");
  eq(formatBytes(999), "999 bytes", "just under a KB");
  eq(formatBytes(1_000), "1 KB", "one KB");
  eq(formatBytes(1_500), "2 KB", "KB rounds to whole");
  eq(formatBytes(4_096), "4 KB", "4 KB");
  eq(formatBytes(33_600_000), "33.6 MB", "33.6 MB");
  eq(formatBytes(1_600_000_000), "1.6 GB", "1.6 GB");
  eq(formatBytes(10_000_000_000), "10 GB", "10 GB not 1 GB");
  eq(formatBytes(20_000_000_000), "20 GB", "20 GB");
  eq(formatBytes(100_000_000_000), "100 GB", "100 GB not 1 GB");
  eq(formatBytes(205_940_000_000), "205.94 GB", "205.94 GB");
  eq(formatBytes(1_000_000_000_000), "1 TB", "1 TB");
  eq(formatBytes(1_023_000_000_000), "1.02 TB", "1.02 TB");

  section("item rules");
  const at = (days: number): Item =>
    item({
      id: "x", category: "tools", name: "X", detail: "d", size: 1, safety: "safe",
      action: { kind: "manual", text: "" }, modified: now - days * day,
    });
  eq(idleDays(at(20), now), 20, "idle days");
  eq(idleDays(at(0), now), 0, "idle zero");
  eq(idleLabel(at(13), now), null, "13 days says nothing");
  eq(idleLabel(at(14), now), "14 days idle", "14 days");
  eq(idleLabel(at(20), now), "20 days idle", "20 days");
  eq(idleLabel(at(40), now), "1 month idle", "1 month");
  eq(idleLabel(at(370), now), "1 year idle", "1 year");
  const sample = fixture.items(now)[0];
  isTrue(matches(sample, "npm"), "matches the name");
  isTrue(matches(sample, "TARBALLS"), "matches the detail, case-insensitively");
  isTrue(matches(sample, "package"), "matches the category title");
  isTrue(!matches(sample, "docker"), "no match is no match");
  isTrue(matches(sample, ""), "empty filter matches everything");
  const steps: Action = {
    kind: "steps",
    steps: [
      { kind: "shutdown_simulators" },
      { kind: "erase_simulator", udid: "ABCD" },
      { kind: "remove_paths", paths: ["/tmp/a", "/tmp/b"] },
    ],
  };
  eq(
    plan(steps).join(" | "),
    "Shut every simulator down first | /usr/bin/xcrun simctl shutdown ABCD | /usr/bin/xcrun simctl erase ABCD | Delete /tmp/a | Delete /tmp/b",
    "plan spells out steps",
  );
  eq(plan({ kind: "privileged", script: "rm -rf /x" })[0], "As administrator: rm -rf /x", "plan marks privileged");
  eq(actionPaths(steps).join(","), "/tmp/a,/tmp/b", "action paths through steps");
  eq(actionPaths({ kind: "command", program: "x", args: [] }).length, 0, "commands claim nothing");
  const claimed = item({
    id: "c", category: "temp", name: "C", detail: "d", size: 1, safety: "safe",
    action: { kind: "remove_paths", paths: ["/tmp/c1"] }, reveal: "/tmp/c2", alsoClaims: ["/tmp/c3"],
  });
  eq(claimedPaths(claimed).join(","), "/tmp/c1,/tmp/c2,/tmp/c3", "claimed paths");
  isTrue(needsAdmin({ kind: "privileged", script: "x" }), "privileged needs admin");
  isTrue(!needsAdmin({ kind: "command", program: "x", args: [] }), "a plain command does not");
  isTrue(isManual({ kind: "manual", text: "x" }), "manual is manual");
  const sorted = [at(1), sample].sort(bySize);
  isTrue(sorted[0] === sample, "largest first, equal sizes by id");

  section("time");
  eq(time.iso8601(0), "1970-01-01T00:00:00Z", "the epoch in UTC");
  eq(time.date(0), "1970-01-01", "date only");
  eq(time.parseIso8601("1970-01-01T00:00:00Z"), 0, "parses the epoch");
  eq(time.parseIso8601(time.iso8601(now)), Math.floor(now), "round trip");
  eq(time.parseIso8601("2026-09-26T10:36:28.9Z"), time.parseIso8601("2026-09-26T10:36:28Z"), "fractional seconds ignored");
  eq(time.parseIso8601("garbage"), null, "garbage is null");
  eq(time.parseIso8601("1969-12-31T23:59:59Z"), null, "before the epoch is null");

  section("paths");
  eq(sys.join("/", "a"), "/a", "join absolute");
  eq(sys.join("a", "b"), "a/b", "join relative");
  eq(sys.join("/a/", "/b"), "/a/b", "join normalises slashes");
  eq(sys.join("a", ""), "a", "empty parts change nothing");
  eq(sys.baseName("/a/b.txt"), "b.txt", "base name");
  eq(sys.baseName("b"), "b", "bare name");
  eq(sys.dirName("/a/b"), "/a", "parent");
  eq(sys.dirName("/b"), "/", "root child's parent");
  eq(sys.dirName("/"), null, "root has no parent");
  eq(sys.dirName("rel"), null, "relative has no parent");
  isTrue(sys.isWithin("/a/b/c", "/a/b"), "inside");
  isTrue(sys.isWithin("/a/b", "/a/b"), "equal counts as inside");
  isTrue(!sys.isWithin("/a/bc", "/a/b"), "prefix is not inside");
  eq(abbreviate("/Users/x/devv", "/Users/x"), "~/devv", "abbreviated");
  eq(abbreviate("/Users/x", "/Users/x"), "~", "home itself");
  eq(stemOf("/a/b/UTM.utm"), "UTM", "stem");
  eq(extensionIs("/a/b/x.utm", "utm"), true, "extension");
  eq(extensionIs("/a/.git", "git"), false, "dot files have no extension");

  section("guard");
  eq(guard.check("relative", home), "not_absolute", "relative refused");
  eq(guard.check("/a/../b", home), "contains_dot", ".. refused");
  eq(guard.check("/a/./b", home), "contains_dot", ". refused");
  eq(guard.check("/Users", home), "protected_folder", "/Users");
  eq(guard.check("/Users/Shared", home), "protected_folder", "/Users/Shared");
  eq(guard.check("/opt/homebrew", home), "protected_folder", "the Homebrew prefix");
  eq(guard.check(home, home), "protected_folder", "home");
  eq(guard.check(`${home}/Library`, home), "protected_folder", "Library");
  eq(guard.check(`${home}/Library/`, home), "protected_folder", "trailing slash does not slip through");
  eq(guard.check(`${home}/.Trash`, home), "protected_folder", "Trash");
  eq(guard.check(`${home}/Library/Caches/com.example`, home), null, "children may go");
  const exe = sys.executablePath();
  isTrue(exe !== null, "own path known");
  if (exe !== null) eq(guard.check(exe, home), "app_inside", "refuses its own location");
  const guardTmp = sys.makeTempDir()!;
  sys.symlink("/Users", `${guardTmp}/ulink`);
  eq(guard.check(`${guardTmp}/ulink/${sys.baseName(home)}`, home), "symlinked_target", "a symlinked parent cannot smuggle home");
  sys.removeTree(guardTmp);

  section("walker");
  const tmp = sys.makeTempDir()!;
  isTrue(tmp.startsWith("/"), "temp dir");
  isTrue(sys.isDir(tmp), "temp is a directory");
  sys.makePath(`${tmp}/deep/er`);
  isTrue(sys.isDir(`${tmp}/deep/er`), "makePath builds deep");
  sys.publishFile(`${tmp}/round.txt`, "payload");
  eq(sys.readFile(`${tmp}/round.txt`), "payload", "read back");
  eq(sys.readFile(`${tmp}/missing.txt`), null, "missing file is null");
  sys.symlink("/definitely/not/here", `${tmp}/dangling`);
  eq(sys.exists(`${tmp}/dangling`), false, "exists follows the link");
  eq(sys.lexists(`${tmp}/dangling`), true, "lexists does not");
  isTrue(sys.isSymlink(`${tmp}/dangling`), "it is a symlink");
  eq(sys.realpath("/var"), "/private/var", "realpath resolves");
  isTrue(sys.onBootVolume(tmp), "temp is on the boot volume");
  const children = sys.children(tmp);
  eq(children.length, 3, "children counted");
  isTrue(children[0].path.endsWith("/dangling"), "children sorted");
  eq(children[0].kind, "other", "link kind");
  eq(children[1].kind, "dir", "directory kind");
  eq(children[2].kind, "file", "file kind");
  eq(sys.unlink(`${tmp}/round.txt`), 0, "unlink");
  eq(sys.exists(`${tmp}/round.txt`), false, "unlinked");
  eq(sys.rmdir(`${tmp}/deep/er`), 0, "rmdir");
  isTrue(sys.mode("/usr/bin/true") !== null && (sys.mode("/usr/bin/true")! & 0o111) !== 0, "mode is executable");
  isTrue(sys.mtime("/usr/bin/true") !== null, "mtime");
  isTrue(sys.diskSpace().free > 0, "free space");
  isTrue(sys.diskSpace().capacity >= sys.diskSpace().free, "capacity holds free");
  const tick = sys.monotonicMs();
  isTrue(sys.monotonicMs() >= tick, "monotonic moves forward");
  const mem = sys.memInfo();
  isTrue(mem.footprint > 0 && mem.peak >= mem.footprint && mem.rss > 0, "memInfo reports task_vm_info");
  sys.makePath(`${tmp}/walk/a/b`);
  for (let i = 0; i < 4; i++) sys.publishFile(`${tmp}/walk/a/b/f${i}.txt`, "0123456789".repeat(800));
  const measured = sys.measure(`${tmp}/walk`);
  isTrue(measured.bytes >= 32_000, "the walker counts file bytes");
  isTrue(measured.newest !== null && measured.newest >= now - 60, "the walker finds the newest");
  const du = proc.probe("/usr/bin/du", ["-k", `${tmp}/walk`]);
  if (du !== null) {
    const kb = Number(du.trim().split("\t")[0]);
    const ratio = measured.bytes / (kb * 1024);
    isTrue(kb > 0 && ratio > 0.4 && ratio < 2.5, "the walker agrees with du");
  }
  sys.removeTree(tmp);
  eq(sys.exists(tmp), false, "removeTree");

  section("processes");
  const echoed = proc.run("/bin/echo", ["hi"], false, 5_000);
  eq(echoed.status, 0, "echo exits 0");
  eq(echoed.text, "hi\n", "echo output");
  isTrue(proc.ok(echoed), "ok");
  const no = proc.run("/usr/bin/false", [], true, 5_000);
  eq(no.status, 1, "false exits 1");
  isTrue(!proc.ok(no), "not ok");
  const slow = proc.run("/bin/sleep", ["2"], false, 250);
  eq(slow.timedOut, true, "the deadline kills");
  eq(proc.probe("/usr/bin/false", []), null, "a failed probe is null");
  isTrue(proc.probe("/bin/echo", ["x"]) !== null, "a good probe returns text");
  eq(proc.which("ls", ["/bin"]), "/bin/ls", "which finds");
  eq(proc.which("no-such-tool-xyz", ["/usr/bin"]), null, "which misses");
  eq(proc.searchPath(home)[0], "/opt/homebrew/bin", "Homebrew first on the path");
  eq(proc.quote("a b'c"), "'a b'\\''c'", "shell quoting");
  eq(proc.wasCancelled("execution error: User canceled. (-128)"), true, "cancel detected");
  eq(proc.describeFailure("rm", no), "rm failed (exit 1)", "plain failure");
  const osErr = { status: 2, text: "12:34:56: execution error: boom (-1)\n", timedOut: false };
  eq(proc.describeFailure("rm", osErr), "boom (-1)", "osascript failure");
  isTrue(proc.describeFailure("sleep", { status: 9, text: "", timedOut: true }).includes("was still running"), "timeout explained");

  section("reclaim");
  const rtmp = sys.makeTempDir()!;
  sys.publishFile(`${rtmp}/f1`, "x");
  sys.publishFile(`${rtmp}/f2`, "x");
  sys.publishFile(`${rtmp}/f3`, "x");
  sys.makePath(`${rtmp}/ed`);
  sys.publishFile(`${rtmp}/ed/in1`, "x");
  sys.publishFile(`${rtmp}/ed/in2`, "x");
  const removed = reclaim.perform({ kind: "remove_paths", paths: [`${rtmp}/f1`] }, false, options);
  eq(removed.ok, true, "remove_paths runs");
  eq(sys.lexists(`${rtmp}/f1`), false, "gone");
  const refused = reclaim.perform({ kind: "remove_paths", paths: [`${home}/Library`] }, false, options);
  isTrue(!refused.ok && refused.failure.kind === "refused", "Library is refused");
  eq(reclaim.perform({ kind: "remove_paths", paths: ["relative"] }, false, options).ok, true, "missing paths are skipped");
  const emptied = reclaim.perform({ kind: "empty_directories", dirs: [`${rtmp}/ed`] }, false, options);
  eq(emptied.ok && sys.children(`${rtmp}/ed`).length === 0, true, "empty_directories keeps the folder");
  sys.symlink(`${rtmp}/f2`, `${rtmp}/ed-link`);
  const sym = reclaim.perform({ kind: "empty_directories", dirs: [`${rtmp}/ed-link`] }, false, options);
  isTrue(!sym.ok && sym.failure.kind === "refused", "a symlinked folder is refused");
  const stepped = reclaim.perform(
    { kind: "steps", steps: [{ kind: "command", program: "/usr/bin/true", args: [] }, { kind: "remove_paths", paths: [`${rtmp}/f2`] }] },
    false,
    options,
  );
  eq(stepped.ok, true, "steps run in order");
  eq(sys.lexists(`${rtmp}/f2`), false, "the second step ran");
  const halted = reclaim.perform(
    { kind: "steps", steps: [{ kind: "command", program: "/usr/bin/false", args: [] }, { kind: "remove_paths", paths: [`${rtmp}/f3`] }] },
    false,
    options,
  );
  eq(halted.ok, false, "steps stop at the first failure");
  eq(sys.lexists(`${rtmp}/f3`), true, "the rest was left alone");
  sys.makePath(`${rtmp}/p/a/b`);
  sys.publishFile(`${rtmp}/p/a/b/old.txt`, "x");
  sys.symlink("/Users", `${rtmp}/p/link`);
  reclaim.prune(`${rtmp}/p`, 0);
  eq(sys.lexists(`${rtmp}/p/a/b/old.txt`), false, "prune deletes old files");
  eq(sys.lexists(`${rtmp}/p/a/b`), false, "prune removes emptied folders");
  eq(sys.lexists(`${rtmp}/p/a`), false, "prune works deepest first");
  eq(sys.isSymlink(`${rtmp}/p/link`), true, "prune never touches links");
  eq(reclaim.perform({ kind: "prune_older_than", dir: `${rtmp}/p`, days: 0 }, false, options).ok, true, "prune_older_than runs");
  eq(reclaim.perform({ kind: "manual", text: "x" }, false, options).ok, true, "manual is a no-op");
  const root = reclaim.perform({ kind: "privileged", script: "true" }, false, options);
  isTrue(!root.ok && root.failure.kind === "needs_admin", "no prompt without consent");
  sys.publishFile(`${rtmp}/sysdata-test-trashfile.txt`, "x");
  const trashed = reclaim.perform({ kind: "remove_paths", paths: [`${rtmp}/sysdata-test-trashfile.txt`] }, true, options);
  eq(trashed.ok && trashed.trashed, true, "review deletions go to the Trash");
  sys.removeTree(`${home}/.Trash/sysdata-test-trashfile.txt`);
  eq(
    reclaim.combinedScript(["a", "b"]),
    `failed='' ; ( a ) || failed="$failed 0" ; ( b ) || failed="$failed 1" ; [ -z "$failed" ] || { echo "SYSDATA_FAILED:$failed" >&2; exit 1; }`,
    "one script, one prompt",
  );
  eq(JSON.stringify(reclaim.failedIndices("before\nSYSDATA_FAILED: 1 3\nafter")), "[1,3]", "which subscripts failed");
  eq(reclaim.failedIndices("SYSDATA_FAILED: \n"), null, "no numbers, no answer");
  eq(reclaim.failedIndices("clean"), null, "no marker");
  eq(reclaim.withoutMarker("keep\nSYSDATA_FAILED: 1\nkeep2"), "keep\nkeep2", "marker stripped");
  const safeRow = item({ id: "s", category: "tools", name: "S", detail: "d", size: 1, safety: "safe", action: { kind: "remove_paths", paths: [] } });
  const reviewRow = item({ id: "r", category: "tools", name: "R", detail: "d", size: 1, safety: "review", action: { kind: "remove_paths", paths: [] } });
  const trashRow = item({ id: "t", category: "trash", name: "T", detail: "d", size: 1, safety: "safe", action: { kind: "empty_directories", dirs: [] } });
  eq(reclaim.goesToTrash(safeRow, false), false, "safe rows are deleted outright");
  eq(reclaim.goesToTrash(safeRow, true), true, "safe rows can be trashed on request");
  eq(reclaim.goesToTrash(reviewRow, false), true, "review rows go to the Trash");
  eq(reclaim.goesToTrash(trashRow, true), false, "the Trash is never re-trashed");
  const btmp = sys.makeTempDir()!;
  sys.publishFile(`${btmp}/gone.txt`, "x");
  const batch = [
    item({ id: "b1", category: "tools", name: "Root", detail: "d", size: 10, safety: "safe", action: { kind: "privileged", script: "true" } }),
    item({ id: "b2", category: "temp", name: "File", detail: "d", size: 10, safety: "safe", action: { kind: "remove_paths", paths: [`${btmp}/gone.txt`] } }),
  ];
  const log: string[] = [];
  reclaim.runBatch(batch, options, (e) => {
    if (e.kind === "busy") log.push(`busy:${e.ids.join(",")}`);
    else if (e.kind === "done") log.push(`done:${e.ids.join(",")}`);
    else if (e.kind === "failed") log.push(`failed:${e.ids.join(",")}`);
    else log.push(e.kind);
  });
  eq(log.join(" "), "busy:b1 failed:b1 busy:b2 done:b2", "the batch reports in order");
  eq(sys.lexists(`${btmp}/gone.txt`), false, "the batch deleted");
  sys.removeTree(btmp);
  sys.removeTree(rtmp);

  section("model");
  const m = new Model(null);
  const rows = fixture.items(now);
  m.beginScan(false);
  m.acceptBatch(rows, 1, 18, false);
  isTrue(m.scanning, "scanning");
  eq(m.groups()[0].category, "xcode", "fixed category order while scanning");
  m.finishScan(rows, { free: 212_000_000_000, capacity: 994_000_000_000, purgeable: 5_000_000_000 });
  eq(m.scanning, false, "scan finished");
  eq(m.groups()[0].category, "packages", "largest group first once done");
  let total = 0;
  for (const r of rows) total += bytesOf(r);
  eq(m.measuredBytes(), total, "the headline total");
  m.toggleSafe();
  eq(m.selected.size, 5, "every safe row ticked");
  m.toggleSafe();
  eq(m.selected.size, 0, "a second press unticks");
  const single = m.confirmation([m.item("pkg-npm")!], true);
  eq(single.title, "Delete npm cache?", "single title");
  eq(single.body, "Frees about 33.6 MB. It is regenerated automatically when needed.", "single body");
  eq(m.confirmation([m.item("tool-.codex")!], true).body, "Frees about 1.3 GB. It goes to the Trash first.", "review body");
  const pair = m.confirmation([m.item("log-unified")!, m.item("xcode-DerivedData")!], false);
  eq(pair.title, "Delete 2 items?", "pair title");
  isTrue(pair.body.includes("1 needs an administrator password, asked once."), "the password is mentioned once");
  m.toggleSelected("pkg-npm");
  isTrue(m.selected.has("pkg-npm"), "selected");
  m.apply({ kind: "done", ids: ["pkg-npm"], trashed: false, freed: 123 });
  eq(m.item("pkg-npm"), null, "done removes the row");
  eq(m.reclaimed, 123, "reclaimed counted");
  m.apply({ kind: "failed", ids: [], message: "boom" });
  eq(m.errors.length, 1, "errors kept");
  m.hide("pkg-cargo");
  eq(m.visible().length, rows.length - 2, "hidden");
  m.unhideAll();
  eq(m.visible().length, rows.length - 1, "unhidden");
  m.toggleSelected("pkg-homebrew-/opt/homebrew");
  isTrue(!m.selected.has("pkg-homebrew-/opt/homebrew"), "manual rows cannot be ticked");
  m.busy.add("xcode-DerivedData");
  m.toggleSafe();
  const run = m.batch(m.selectedItems());
  isTrue(run.every((i) => i.id !== "xcode-DerivedData"), "busy rows are skipped");
  eq(m.errors.length, 0, "a new batch clears errors");
  m.apply({ kind: "stopped", deleted: 1, remaining: ["pkg-cargo"] });
  isTrue(m.selected.has("pkg-cargo"), "stopped reselects the rest");
  eq(m.errors.length, 0, "stopped clears errors");
  const stmp = sys.makeTempDir()!;
  const statePath = `${stmp}/state.json`;
  sys.publishFile(statePath, "{corrupt");
  const m2 = new Model(statePath);
  eq(m2.hidden.size, 0, "corrupt state ignored");
  m2.hide("zzz");
  m2.setSafeToTrash(true);
  const m3 = new Model(statePath);
  isTrue(m3.hidden.has("zzz"), "hidden rows persist");
  eq(m3.safeToTrash, true, "the trash setting persists");
  sys.removeTree(stmp);

  section("json");
  const space = { free: 212_000_000_000, capacity: 994_000_000_000, purgeable: 5_000_000_000 };
  const parsed = JSON.parse(inventory(fixture.items(now), space, now)) as {
    generatedAt: string; freeBytes: number; purgeableBytes: number; totalBytes: number;
    items: { id: string; sizeBytes: number }[];
  };
  eq(parsed.items.length, 10, "every row");
  eq(parsed.items[0].id, "xcode-DerivedData", "largest first");
  eq(parsed.freeBytes, 212_000_000_000, "free bytes");
  eq(parsed.purgeableBytes, 5_000_000_000, "purgeable bytes");
  let descending = true;
  for (let i = 1; i < parsed.items.length; i++) if (parsed.items[i].sizeBytes > parsed.items[i - 1].sizeBytes) descending = false;
  isTrue(descending, "sorted largest first");
  let sum = 0;
  for (const r of parsed.items) sum += r.sizeBytes;
  eq(parsed.totalBytes, sum, "the total is the sum");
  eq(parsed.generatedAt, time.iso8601(now), "generated now");

  section("scan");
  const s = new Scan({ home: "/Users/x", fullDiskAccess: false, system: false, pathDirs: [], developerDir: null });
  eq(s.at("Library/Caches"), "/Users/x/Library/Caches", "at");
  eq(s.isProtected("/Users/x/Documents"), true, "Documents is protected");
  eq(s.isProtected("/Users/x/Downloads/thing"), true, "protected children included");
  const open = new Scan({ home: "/Users/x", fullDiskAccess: true, system: false, pathDirs: [], developerDir: null });
  eq(open.isProtected("/Users/x/Documents"), false, "with Full Disk Access, nothing is");
  eq(s.which("ls"), null, "nothing found on an empty path");
  eq(s.simctl<string[]>([]), null, "no simctl without developer tools");
  eq(s.dirItem("missing", "tools", "M", "d", "/no/such/path-xyz", "safe", { kind: "manual", text: "" }), null, "missing places make no row");
  const stmp2 = sys.makeTempDir()!;
  sys.publishFile(`${stmp2}/f`, "0123456789".repeat(900));
  const found = s.dirItem("found", "tools", "F", "d", stmp2, "safe", { kind: "remove_paths", paths: [stmp2] });
  isTrue(found !== null && found.size !== null && found.size >= 9_000, "dirItem measures");
  isTrue(found !== null && found.reveal === stmp2, "dirItem reveals");
  sys.removeTree(stmp2);

  console.log("");
  if (failed > 0) exitFailed();
  console.log(`${ran} checks passed`);
}

main();
