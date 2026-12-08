import * as Schema from "effect/Schema"
import { Safety, type Snapshot } from "../snapshot"

const categoryTitles: Readonly<Record<string, string>> = {
  snapshots: "Time Machine snapshots",
  simulators: "Simulator devices",
  runtimes: "Simulator runtimes",
  xcode: "Xcode",
  packages: "Package managers",
  tools: "Developer tool data",
  ai: "AI models and tools",
  logs: "Logs & diagnostics",
  temp: "Temporary files",
  docker: "Docker",
  vms: "Virtual machines",
  trash: "Trash",
  backups: "iOS device backups",
  shared: "Shared & other users",
  android: "Android",
  apps: "App data & caches",
  projects: "Project build folders",
  system: "System",
  other: "Other large folders"
}

const InventoryItem = Schema.Struct({
  id: Schema.String,
  category: Schema.String,
  name: Schema.String,
  sizeBytes: Schema.NullOr(Schema.Number),
  safety: Safety,
  manual: Schema.Boolean
})

const Inventory = Schema.Struct({
  freeBytes: Schema.Number,
  totalBytes: Schema.Number,
  items: Schema.Array(InventoryItem)
})
const decodeInventory = Schema.decodeUnknownSync(Schema.fromJsonString(Inventory))

export function snapshotFromScan(json: string): Snapshot {
  const inventory = decodeInventory(json)
  return {
    scanning: false,
    hasScanned: true,
    phase: "done",
    probesFinished: 0,
    probesTotal: 0,
    fullDiskAccess: true,
    measured: inventory.totalBytes,
    free: inventory.freeBytes,
    capacity: 0,
    hiddenCount: 0,
    notice: null,
    error: null,
    items: inventory.items.map(item => ({
      id: item.id,
      name: item.name,
      category: item.category,
      categoryTitle: categoryTitles[item.category] ?? item.category,
      safety: item.safety,
      size: item.sizeBytes,
      manual: item.manual,
      busy: false
    }))
  }
}
