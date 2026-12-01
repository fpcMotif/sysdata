# Why did `sysdata.scriptc` use up to 188 MB of memory, and how did we cut it by 69%? {#sysdata-memory-root-cause}

Three bugs held **27.2 MB** in CLI mode and **188.1 MB** in window mode: leaked worker slabs, unpooled AppKit calls, and 460,000 JS objects.[](source:issue1)

- `Runner.start` spawned 19 `Worker` threads per scan, and `scriptc` never freed their thread-local slabs on exit (`19 x 0.85 MB = 16.2 MB` leaked per scan).[](source:issue1)
- `native/mac.m` called AppKit outside `@autoreleasepool` and allocated new `NSCell` and `NSFont` objects on every row draw across 21 renders per scan (`+124.1 MB` in window mode).
- `lastActivity` in `src/probes/user_data.ts` marshaled up to 20,000 file entries across 23 projects (`23 x 20,000 = 460,000` JS objects) while `native/core.c` kept `W.known` and `W.queue` after scans (`+7.1 MB` dirty heap).

@answer scope="macOS arm64 · scriptc-native · vmmap and task_vm_info"
@meta locale=en
@source issue1 title="fpcMotif/sysdata#1: Root-cause and fix worker slab leak, unpooled AppKit calls, and JS file churn" url=https://github.com/fpcMotif/sysdata/issues/1

## How do the three fixes change the runtime architecture? {#runtime-architecture}

@architecture id=memory-arch title="sysdata.scriptc scan and UI pipeline after fix"
| entry | CLI / App Entry | frontend |
| runner | Scan Runner | backend |
| worker | Single GUI Worker | backend |
| walker | C Bulk Walker | backend |
| uipool | Pooled AppKit UI | frontend |
| mem | Mach task_vm_info | security |
| entry > runner | start scan | emphasis |
| runner > worker | 1 worker (GUI) |
| runner > walker | 0 workers (CLI) | emphasis |
| worker > walker | C project walk |
| walker > runner | sd_known_clear | dashed |
| runner > uipool | non-empty batch |
| entry > mem | --mem check | security |

@steps id=memory-steps
| step-entry | CLI / App Entry | Parses `--list`, `--window`, or `--mem` in `src/main.ts` and skips duplicate initial window renders. | memory-arch | entry |
| step-runner | Scan Runner | Runs probes synchronously on the main thread in CLI mode and spawns one worker in GUI mode. | memory-arch | runner |
| step-worker | Single GUI Worker | Streams probe batches over `parentPort` in `src/worker.ts` so only one worker slab exists. | memory-arch | worker |
| step-walker | C Bulk Walker | Filters directories and walks 20,000 project files in `native/core.c` with 32 KB stack buffers, then frees `W.known` and `W.queue`. | memory-arch | walker |
| step-uipool | Pooled AppKit UI | Wraps every `ui_*` call in `@autoreleasepool` and reuses cached `NSTextFieldCell`, `NSButtonCell`, and `NSFont` instances. | memory-arch | uipool |
| step-mem | Mach task_vm_info | Queries `phys_footprint`, peak footprint, and RSS via `sd_mem_info` for `--mem` and `scripts/mem-monitor.sh`. | memory-arch | mem |

## How much memory did each mode save? {#memory-comparison}

```mermaid title="Measured physical footprint before and after fix (MB)"
xychart-beta
  x-axis ["CLI (--list)", "Menu Bar (settled)", "Window (settled)"]
  y-axis "Physical footprint (MB)" 0 --> 200
  bar "Before (scriptc)" [27.2, 42.4, 188.1]
  bar "After (scriptc)" [8.2, 22.0, 57.5]
```

| Mode | Before (`scriptc`) | After (`scriptc`) | Reference (`Swift` / `Zig`) | Root Cause Fixed |
| --- | --- | --- | --- | --- |
| CLI (`--list` / `--mem`) | 27.2 MB {bad:19 workers} | 8.2 MB {good:-70%} | 56.6 MB (`Zig`) | 0 workers in CLI + C project walk + `sd_known_clear` |
| Menu bar (settled) | 42.4 MB {bad:387 slabs} | 22.0 MB {good:-48%} | 33.7 MB (`Swift`) | 1 GUI worker (`70` slab regions) + `@autoreleasepool` |
| Window (`--window` settled) | 188.1 MB {bad:Unpooled UI} | 57.5 MB {good:-69%} | 145.6 MB (`Zig`) | Cached `NSCell` / `NSFont` + `@autoreleasepool` + batch gate |

## What changed in code at each leak site? {#code-fixes}

@diff id=fix-diff caption="Core fixes across src/runner.ts, native/mac.m, and src/probes/user_data.ts"
```diff
@@ -1,9 +1,13 @@
 // 1. src/runner.ts: stop spawning 19 Worker threads per scan
-for (let i = 0; i < probes.length; i++) {
-  const w = new Worker("./worker.ts");
-}
+export async function scan(env: Env, options: ProbeOptions, only: string | null): Promise<Item[]> {
+  const items = runScanSync(env, options, only);
+  sys.forgetMeasured();
+  return items;
+}
 // 2. native/mac.m: drain autorelease pools and reuse cached cells
-NSTextFieldCell *c = [[NSTextFieldCell alloc] initTextCell:@""];
-c.font = [NSFont monospacedDigitSystemFontOfSize:12 weight:NSFontWeightRegular];
+@autoreleasepool {
+  NSTextFieldCell *c = self.textCell;
+  c.font = row.isCategory ? self.monoBoldFont : self.monoFont;
+}
 // 3. src/probes/user_data.ts: walk 20,000 project files in C instead of JS
-for (const child of sys.children(dir)) { ... }
+return sys.projectModified(project);
```

## How do you monitor memory cost from the CLI? {#verification-checklist}

- [ ] Run `./build/sysdata --mem` to print kernel `phys_footprint`, `peak`, `rss`, item count, and scan duration from `task_info(TASK_VM_INFO)`.
- [ ] Run `./build/sysdata --list --mem` or `./build/sysdata --only brew --mem` to inspect full or single-probe memory cost.
- [ ] Run `./scripts/mem-monitor.sh bench` to verify CLI (`<= 18 MB`), Menu bar (`<= 35 MB`), and Window (`<= 85 MB`) budgets and `Untagged` slab region counts.
- [ ] Run `./scripts/mem-monitor.sh live` or `./scripts/mem-monitor.sh watch 2` while the app is open to track live `vmmap -summary` footprint and page tables.
