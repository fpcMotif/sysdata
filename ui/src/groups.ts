import type { ScanItem } from "./snapshot"

export type Group = {
  readonly category: string
  readonly title: string
  readonly items: readonly ScanItem[]
  readonly total: number
  readonly measurable: boolean
}

export function formatBytes(bytes: number): string {
  if (bytes < 1000) return `${bytes} bytes`
  const units = ["kB", "MB", "GB", "TB", "PB"]
  let value = bytes / 1000
  let unit = 0
  while (value >= 1000 && unit < units.length - 1) {
    value /= 1000
    unit += 1
  }
  const digits = unit === 0 ? 0 : unit === 1 ? 1 : 2
  return `${Number(value.toFixed(digits))} ${units[unit]}`
}

export function matches(item: ScanItem, filter: string): boolean {
  const needle = filter.trim().toLowerCase()
  if (needle === "") return true
  return item.name.toLowerCase().includes(needle) || item.categoryTitle.toLowerCase().includes(needle)
}

export function groupItems(items: readonly ScanItem[], filter: string): Group[] {
  const groups = new Map<string, { title: string; items: ScanItem[] }>()
  for (const item of items) {
    if (!matches(item, filter)) continue
    const group = groups.get(item.category)
    if (group) group.items.push(item)
    else groups.set(item.category, { title: item.categoryTitle, items: [item] })
  }
  return [...groups].map(([category, { title, items }]) => ({
    category,
    title,
    items,
    total: items.reduce((sum, item) => sum + (item.size ?? 0), 0),
    measurable: items.some(item => item.size !== null)
  }))
}

export function isSelectable(item: ScanItem): boolean {
  return !item.manual && !item.busy
}

export function keepSelectable(selected: readonly string[], items: readonly ScanItem[]): string[] {
  const selectable = new Set(items.filter(isSelectable).map(item => item.id))
  return selected.filter(id => selectable.has(id))
}

export function setMembership(selected: readonly string[], ids: readonly string[], include: boolean): string[] {
  const chosen = new Set(selected)
  for (const id of ids) {
    if (include) chosen.add(id)
    else chosen.delete(id)
  }
  return [...chosen]
}

export function safeIds(items: readonly ScanItem[], filter: string): string[] {
  return items.filter(item => item.safety === "safe" && isSelectable(item) && matches(item, filter)).map(item => item.id)
}

export function phrase(phrases: Readonly<Record<string, string>>, key: string, ...args: readonly (string | number)[]): string {
  let next = 0
  return (phrases[key] ?? key).replace(/%(?:(\d+)\$)?(?:@|lld|ld|d)/g, (_, position: string | undefined) =>
    String(args[position === undefined ? next++ : Number(position) - 1] ?? ""))
}
