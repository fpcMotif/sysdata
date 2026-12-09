// The menu bar app. TypeScript owns the model and every decision; the
// native layer draws a status item, its menu and an optional window, and
// reports clicks back through one callback. Scans and deletes run on
// worker threads, so the menu never waits on a disk or a password prompt.
import {
  uiAlert, uiConfirm, uiInit, uiMenuBegin, uiMenuCommit, uiMenuHeader, uiMenuItem, uiMenuSeparator,
  uiMenuSubBegin, uiMenuSubEnd, uiOnAction, uiPump, uiRow, uiRowsBegin, uiRowsCommit, uiSetTitle,
  uiWindowShow, uiWindowStatus,
} from "./ffi.ts";
import * as fixture from "./fixture.ts";
import { type Item, formatBytes, idleLabel, isManual, safetyLabel } from "./item.ts";
import { Model } from "./model.ts";
import { reclaim, scan } from "./runner.ts";
import { makeEnv } from "./scan.ts";
import * as sys from "./sys.ts";

type Target =
  | { kind: "reveal" | "delete" | "hide" | "toggle"; id: string }
  | { kind: "rescan" | "clean-safe" | "clean-selected" | "select-safe" | "window" | "unhide" | "safe-to-trash" | "quit" };

const ACT_MENU = 1;
const ACT_TOGGLE = 2;
const ACT_REVEAL = 3;
const ACT_BUTTON = 4;

/** Window buttons, right to left, as the native layer numbers them from 1. */
const buttons: Target[] = [{ kind: "clean-selected" }, { kind: "select-safe" }, { kind: "rescan" }];
const buttonLabels = ["Clean Selected…", "Select Safe", "Rescan"];

const ACTIONABLE_MAX_LINES = 14;

export class App {
  readonly model: Model;
  private menuTargets = new Map<number, Target>();
  /** Window rows by tag; tags are indexes into this list. */
  private rowIds: string[] = [];
  private deleting = false;
  private windowShown = false;

  constructor(readonly useFixture: boolean) {
    this.model = new Model(useFixture ? null : `${sys.home()}/Library/Application Support/sysdata-scriptc/state.json`);
  }

  run(openWindow: boolean): void {
    uiInit();
    uiOnAction((kind: number, tag: number) => this.onAction(kind, tag));
    if (this.useFixture) {
      this.model.finishScan(fixture.items(sys.now()), { free: 212_000_000_000, capacity: 994_000_000_000, purgeable: 0 });
    } else {
      void this.startScan(false);
    }
    if (openWindow) this.showWindow();
    else this.render();
    const loop = (): void => {
      // Idle: block in AppKit for up to 50 ms; while workers report, hand
      // the thread back sooner so their messages land promptly.
      uiPump(this.model.scanning || this.deleting ? 0.016 : 0.5);
      setTimeout(loop, 0);
    };
    loop();
  }

  private async startScan(quiet: boolean): Promise<void> {
    if (this.model.scanning || this.useFixture) return;
    this.model.beginScan(quiet);
    this.render();
    const items = await scan(makeEnv(true), {
      onBatch: (batch: Item[], finished: number, total: number) => {
        this.model.acceptBatch(batch, finished, total, quiet);
        if (batch.length > 0 && !(quiet && this.model.scanned)) this.render();
        else if (this.windowShown) uiWindowStatus(this.statusLine());
      },
      onCatchAll: () => {
        this.model.acceptCatchAll();
        if (this.windowShown) uiWindowStatus(this.statusLine());
      },
    });
    this.model.finishScan(items, sys.diskSpace());
    this.render();
  }

  private onAction(kind: number, tag: number): void {
    if (kind === ACT_MENU) {
      const t = this.menuTargets.get(tag);
      if (t !== undefined) this.perform(t);
    } else if (kind === ACT_TOGGLE) {
      const id = this.rowIds[tag];
      if (id !== undefined) this.perform({ kind: "toggle", id });
    } else if (kind === ACT_REVEAL) {
      const id = this.rowIds[tag];
      if (id !== undefined) this.perform({ kind: "reveal", id });
    } else if (kind === ACT_BUTTON) {
      const t = buttons[tag - 1];
      if (t !== undefined) this.perform(t);
    }
  }

  private perform(t: Target): void {
    const m = this.model;
    switch (t.kind) {
      case "reveal": {
        const i = m.item(t.id);
        if (i !== null && i.reveal !== null && !this.useFixture) sys.reveal(i.reveal);
        break;
      }
      case "delete": {
        const i = m.item(t.id);
        if (i !== null) void this.deleteItems([i], true);
        break;
      }
      case "hide":
        m.hide(t.id);
        break;
      case "toggle":
        m.toggleSelected(t.id);
        break;
      case "rescan":
        void this.startScan(true);
        break;
      case "clean-safe":
        void this.deleteItems(m.safeItems(), false);
        break;
      case "clean-selected":
        void this.deleteItems(m.selectedItems(), false);
        break;
      case "select-safe":
        m.toggleSafe();
        break;
      case "window":
        this.showWindow();
        break;
      case "unhide":
        m.unhideAll();
        break;
      case "safe-to-trash":
        m.setSafeToTrash(!m.safeToTrash);
        break;
      case "quit":
        process.exit(0);
    }
    this.render();
  }

  /** Asks first, listing every operation, then runs the batch on a worker. */
  private async deleteItems(chosen: Item[], single: boolean): Promise<void> {
    const m = this.model;
    if (this.deleting) {
      uiAlert("A delete is already running", "Wait for it to finish, then try again.");
      return;
    }
    const items = chosen.filter((i) => !isManual(i.action) && !m.busy.has(i.id));
    if (items.length === 0) return;
    const c = m.confirmation(items, single);
    let lines = m.plan(items);
    if (lines.length > ACTIONABLE_MAX_LINES) {
      lines = [...lines.slice(0, ACTIONABLE_MAX_LINES), `…and ${lines.length - ACTIONABLE_MAX_LINES} more`];
    }
    const body = `${c.body}\n\n${lines.join("\n")}`;
    if (uiConfirm(c.title, body, items.length === 1 ? "Delete" : `Delete ${items.length}`, true) !== 1) return;
    const batch = m.batch(items);
    if (this.useFixture) {
      // Fixture mode never touches the disk: the rows simply go.
      for (const i of batch) m.apply({ kind: "done", ids: [i.id], trashed: false, freed: i.size ?? 0 });
      this.render();
      return;
    }
    this.deleting = true;
    this.render();
    await reclaim(batch, { home: sys.home(), safeToTrash: m.safeToTrash, allowAdmin: true }, (e) => {
      m.apply(e);
      this.render();
    });
    this.deleting = false;
    m.space = sys.diskSpace();
    this.render();
    if (m.errors.length > 0) uiAlert("Some items were not deleted", m.errors.join("\n\n"));
  }

  private showWindow(): void {
    this.windowShown = true;
    uiWindowShow("System Data", buttonLabels.join("\0"));
    this.render();
  }

  private statusLine(): string {
    const m = this.model;
    const parts: string[] = [];
    if (m.scanning) parts.push(m.phase);
    if (this.deleting) parts.push("Deleting…");
    if (m.selected.size > 0) parts.push(`${m.selected.size} selected, ${formatBytes(m.selectedBytes())}`);
    if (m.reclaimed > 0) parts.push(`${formatBytes(m.reclaimed)} reclaimed`);
    if (m.notice.length > 0) parts.push(m.notice);
    if (m.space.capacity > 0) parts.push(`${formatBytes(m.space.free)} free of ${formatBytes(m.space.capacity)}`);
    return parts.join(" · ");
  }

  render(): void {
    const m = this.model;
    const total = m.measuredBytes();
    uiSetTitle(m.scanned || total > 0 ? formatBytes(total) : "…");
    this.renderMenu();
    if (this.windowShown) this.renderRows();
  }

  private renderMenu(): void {
    const m = this.model;
    const targets = new Map<number, Target>();
    let next = 1;
    const tag = (t: Target): number => {
      targets.set(next, t);
      return next++;
    };
    const now = sys.now();
    uiMenuBegin();
    uiMenuHeader("System Data", formatBytes(m.measuredBytes()));
    const status = this.statusLine();
    if (status.length > 0) uiMenuItem(0, status, "", "", false, 0, 0);
    uiMenuSeparator();
    for (const g of m.groups()) {
      uiMenuHeader(g.title, formatBytes(g.bytes));
      for (const i of g.items) {
        const size = i.size === null ? "—" : formatBytes(i.size);
        const busy = m.busy.has(i.id);
        uiMenuSubBegin(busy ? `${i.name} (deleting…)` : i.name, size, i.detail, 1);
        uiMenuItem(0, i.detail.length > 0 ? i.detail : i.name, "", "", false, 0, 0);
        const idle = idleLabel(i, now);
        uiMenuItem(0, `${safetyLabel(i.safety)}${idle === null ? "" : " · " + idle}`, "", "", false, 0, 0);
        if (i.action.kind === "manual") {
          uiMenuSeparator();
          for (const line of i.action.text.split("\n")) if (line.length > 0) uiMenuItem(0, line, "", "", false, 0, 0);
        }
        uiMenuSeparator();
        if (i.reveal !== null) uiMenuItem(tag({ kind: "reveal", id: i.id }), "Show in Finder", "", "", !this.useFixture, 0, 0);
        if (!isManual(i.action)) {
          uiMenuItem(tag({ kind: "delete", id: i.id }), "Delete…", "", m.plan([i]).join("\n"), !busy && !this.deleting, 0, 0);
        }
        uiMenuItem(tag({ kind: "hide", id: i.id }), "Hide from List", "", "", true, 0, 0);
        uiMenuSubEnd();
      }
    }
    if (m.scanned && m.items.length === 0) uiMenuItem(0, "Nothing large found", "", "", false, 0, 0);
    uiMenuSeparator();
    const safe = m.safeBytes();
    uiMenuItem(tag({ kind: "clean-safe" }), `Clean All Safe Items (${formatBytes(safe)})…`, "", "", safe > 0 && !this.deleting && !m.scanning, 0, 0);
    uiMenuItem(tag({ kind: "window" }), "Open Window", "", "", true, 0, 0);
    uiMenuItem(tag({ kind: "rescan" }), m.scanning ? "Scanning…" : "Rescan", "", "", !m.scanning && !this.useFixture, 0, 0);
    if (m.hidden.size > 0) uiMenuItem(tag({ kind: "unhide" }), `Show ${m.hidden.size} Hidden`, "", "", true, 0, 0);
    uiMenuItem(tag({ kind: "safe-to-trash" }), "Send Safe Items to Trash", "", "Off: Safe items are deleted, since they regenerate and the Trash frees nothing until emptied.", true, m.safeToTrash ? 1 : 0, 0);
    uiMenuSeparator();
    uiMenuItem(tag({ kind: "quit" }), "Quit sysdata", "", "", true, 0, 0);
    uiMenuCommit();
    this.menuTargets = targets;
  }

  private renderRows(): void {
    const m = this.model;
    const ids: string[] = [];
    uiRowsBegin();
    for (const g of m.groups()) {
      uiRow(-1, true, g.title, formatBytes(g.bytes), "", "", false, false);
      for (const i of g.items) {
        const tag = ids.length;
        ids.push(i.id);
        const name = m.busy.has(i.id) ? `${i.name} (deleting…)` : i.name;
        const size = i.size === null ? "—" : formatBytes(i.size);
        uiRow(tag, false, name, size, safetyLabel(i.safety), i.detail, !isManual(i.action), m.selected.has(i.id));
      }
    }
    uiRowsCommit();
    this.rowIds = ids;
    uiWindowStatus(this.statusLine());
  }
}
