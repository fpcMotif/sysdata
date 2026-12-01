// What the list shows and what the person has chosen: the scan's items,
// the hidden and selected ones, the delete in flight. No drawing here, so
// the rules are testable without a screen.
import { type Category, type Item, bytesOf, categories, categoryTitle, formatBytes, isManual, needsAdmin, plan } from "./item.ts";
import { type Event, goesToTrash } from "./reclaim.ts";
import * as sys from "./sys.ts";

export interface Group {
  category: Category;
  title: string;
  bytes: number;
  items: Item[];
}

export interface Confirmation {
  title: string;
  body: string;
}

export class Model {
  items: Item[] = [];
  /** Persisted: hidden ids outlive scans. */
  hidden = new Set<string>();
  selected = new Set<string>();
  busy = new Set<string>();
  /** Ids deleted while a rescan runs, so they do not come back. */
  deletedDuringScan = new Set<string>();
  scanning = false;
  scanned = false;
  phase = "";
  notice = "";
  errors: string[] = [];
  reclaimed = 0;
  space: sys.DiskSpace = { free: 0, capacity: 0, purgeable: 0 };
  /**
   * Send Safe items to the Trash as well. Off: Safe items regenerate, and
   * the Trash frees nothing until it is emptied.
   */
  safeToTrash = false;

  constructor(readonly stateFile: string | null = null) {
    if (stateFile !== null) this.readState(stateFile);
  }

  private readState(path: string): void {
    const text = sys.readFile(path, 1 << 20);
    if (text === null) return;
    try {
      const parsed = JSON.parse(text) as { hidden?: unknown; safeToTrash?: unknown };
      if (Array.isArray(parsed.hidden)) {
        for (const id of parsed.hidden as unknown[]) if (typeof id === "string") this.hidden.add(id);
      }
      if (typeof parsed.safeToTrash === "boolean") this.safeToTrash = parsed.safeToTrash;
    } catch {
      // A corrupt state file costs the hidden list, never the launch.
    }
  }

  private save(): void {
    if (this.stateFile === null) return;
    // Sorted, so the file changes only when the state does.
    const hidden = [...this.hidden].sort();
    const dir = sys.dirName(this.stateFile);
    if (dir !== null) sys.makePath(dir);
    sys.publishFile(this.stateFile, JSON.stringify({ hidden, safeToTrash: this.safeToTrash }));
  }

  item(id: string): Item | null {
    for (const i of this.items) if (i.id === id) return i;
    return null;
  }

  isHidden(i: Item): boolean {
    return this.hidden.has(i.id);
  }

  visible(): Item[] {
    return this.items.filter((i) => !this.isHidden(i));
  }

  /** The System Data this scan found: the headline and the menu bar number. */
  measuredBytes(): number {
    let total = 0;
    for (const i of this.visible()) total += bytesOf(i);
    return total;
  }

  /** Visible Safe rows, without the Trash: emptying it is permanent, and it holds what Review deletions just put there. */
  safeItems(): Item[] {
    return this.visible().filter((i) => i.safety === "safe" && !isManual(i.action) && i.category !== "trash");
  }

  safeBytes(): number {
    let total = 0;
    for (const i of this.safeItems()) total += bytesOf(i);
    return total;
  }

  selectedItems(): Item[] {
    return this.visible().filter((i) => this.selected.has(i.id));
  }

  selectedBytes(): number {
    let total = 0;
    for (const i of this.selectedItems()) total += bytesOf(i);
    return total;
  }

  /** Groups in display order: fixed while results stream in, so rows do not jump; largest first once done. */
  groups(): Group[] {
    const out: Group[] = [];
    for (const category of categories) {
      const items = this.visible().filter((i) => i.category === category);
      if (items.length === 0) continue;
      items.sort((a, b) => bytesOf(b) - bytesOf(a) || (a.id < b.id ? -1 : a.id > b.id ? 1 : 0));
      let bytes = 0;
      for (const i of items) bytes += bytesOf(i);
      out.push({ category, title: categoryTitle(category), bytes, items });
    }
    if (!this.scanning) out.sort((a, b) => b.bytes - a.bytes);
    return out;
  }

  toggleSelected(id: string): void {
    const i = this.item(id);
    if (i === null || isManual(i.action) || this.busy.has(id)) return;
    if (this.selected.has(id)) this.selected.delete(id);
    else this.selected.add(id);
  }

  allSafeSelected(): boolean {
    const safe = this.safeItems();
    return safe.length > 0 && safe.every((i) => this.selected.has(i.id));
  }

  /** Ticks every Safe row; a second press unticks them. */
  toggleSafe(): void {
    const all = this.allSafeSelected();
    for (const i of this.safeItems()) {
      if (all) this.selected.delete(i.id);
      else this.selected.add(i.id);
    }
  }

  hide(id: string): void {
    this.hidden.add(id);
    this.selected.delete(id);
    this.save();
  }

  unhideAll(): void {
    this.hidden.clear();
    this.save();
  }

  setSafeToTrash(on: boolean): void {
    this.safeToTrash = on;
    this.save();
  }

  /** A quiet rescan keeps the current list and selection until the new results replace them. */
  beginScan(quiet: boolean): void {
    const keep = quiet && this.scanned;
    this.scanning = true;
    this.phase = "Measuring known locations…";
    this.deletedDuringScan.clear();
    if (!keep) {
      this.items = [];
      this.selected.clear();
      this.errors = [];
    }
  }

  acceptBatch(items: Item[], finished: number, total: number, quiet: boolean): void {
    if (!(quiet && this.scanned)) {
      for (const i of items) if (!this.deletedDuringScan.has(i.id)) this.items.push(i);
    }
    this.phase = `Measuring… ${finished} of ${total} places`;
  }

  acceptCatchAll(): void {
    this.phase = "Looking for anything else over 500 MB…";
  }

  finishScan(items: Item[], space: sys.DiskSpace): void {
    this.items = items.filter((i) => !this.deletedDuringScan.has(i.id));
    const ids = new Set(this.items.map((i) => i.id));
    for (const id of [...this.selected]) if (!ids.has(id)) this.selected.delete(id);
    this.space = space;
    this.scanning = false;
    this.scanned = true;
    this.phase = "";
  }

  /** What a delete of `items` asks before it runs. */
  confirmation(items: Item[], single: boolean): Confirmation {
    let bytes = 0;
    let allSafe = true;
    const trashed: string[] = [];
    let admin = 0;
    for (const i of items) {
      bytes += bytesOf(i);
      if (i.safety !== "safe") allSafe = false;
      if (goesToTrash(i, this.safeToTrash)) trashed.push(i.name);
      if (needsAdmin(i.action)) admin++;
    }
    const title = single && items.length === 1 ? `Delete ${items[0].name}?` : `Delete ${items.length} items?`;
    let body = bytes > 0 ? `Frees about ${formatBytes(bytes)}. ` : "";
    if (items.length > 0 && trashed.length === 0) {
      if (allSafe) body += items.length === 1 ? "It is regenerated automatically when needed." : "All of it is regenerated automatically when needed.";
    } else if (items.length === 1 && trashed.length === 1) {
      body += "It goes to the Trash first.";
    } else if (trashed.length > 0) {
      body += `${trashed.length} go to the Trash first: ${trashed.join(", ")}.`;
    }
    if (admin > 0) body += ` ${admin} need${admin === 1 ? "s" : ""} an administrator password, asked once.`;
    return { title, body: body.trim() };
  }

  /** Every operation a delete of `items` runs, one per line. */
  plan(items: Item[]): string[] {
    const lines: string[] = [];
    for (const i of items) plan(i.action, lines);
    return lines;
  }

  /** The batch to run: busy and Manual rows left out. */
  batch(items: Item[]): Item[] {
    this.notice = "";
    this.errors = [];
    return items.filter((i) => !isManual(i.action) && !this.busy.has(i.id));
  }

  apply(e: Event): void {
    switch (e.kind) {
      case "busy":
        for (const id of e.ids) this.busy.add(id);
        break;
      case "done":
        for (const id of e.ids) {
          this.items = this.items.filter((i) => i.id !== id);
          this.busy.delete(id);
          this.selected.delete(id);
          if (this.scanning) this.deletedDuringScan.add(id);
        }
        this.reclaimed += e.freed;
        if (e.trashed) this.notice = "Moved to the Trash. Empty the Trash to free the space.";
        break;
      case "failed":
        for (const id of e.ids) this.busy.delete(id);
        this.errors.push(e.message);
        break;
      case "stopped":
        for (const id of e.remaining) this.busy.delete(id);
        this.selected.clear();
        for (const id of e.remaining) if (this.item(id) !== null) this.selected.add(id);
        this.errors = [];
        this.notice = e.deleted === 0 ? "Cancelled. Nothing was deleted." : `Cancelled. ${e.deleted} already deleted, the rest left alone.`;
        break;
    }
  }
}
