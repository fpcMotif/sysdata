import * as Schema from "effect/Schema"

export const Safety = Schema.Literals(["safe", "review", "manual"])

export const ScanItem = Schema.Struct({
  id: Schema.String,
  name: Schema.String,
  category: Schema.String,
  categoryTitle: Schema.String,
  safety: Safety,
  size: Schema.NullOr(Schema.Number),
  manual: Schema.Boolean,
  busy: Schema.Boolean
})
export type ScanItem = typeof ScanItem.Type

export const Snapshot = Schema.Struct({
  scanning: Schema.Boolean,
  hasScanned: Schema.Boolean,
  phase: Schema.String,
  probesFinished: Schema.Number,
  probesTotal: Schema.Number,
  fullDiskAccess: Schema.Boolean,
  measured: Schema.Number,
  free: Schema.Number,
  capacity: Schema.Number,
  hiddenCount: Schema.Number,
  notice: Schema.NullOr(Schema.String),
  error: Schema.NullOr(Schema.String),
  items: Schema.Array(ScanItem)
})
export type Snapshot = typeof Snapshot.Type

export const CommandKind = Schema.Literals(["scan", "reclaim", "hide", "shrink", "unhideAll", "openWindow", "quit"])
export const HostCommand = Schema.Struct({
  seq: Schema.Number,
  kind: CommandKind,
  ids: Schema.Array(Schema.String)
})
export type HostCommand = typeof HostCommand.Type

export type HostEvent = {
  readonly ack?: number
  readonly snapshot?: Snapshot
  readonly phrases?: Readonly<Record<string, string>>
}

export type ItemEvent = {
  readonly action: "toggle" | "delete" | "hide" | "shrink"
  readonly selected?: boolean
}

export type OverviewEvent =
  | { readonly action: "selectSafe" }
  | { readonly action: "plan"; readonly ids: readonly string[] }

export type ConfirmEvent = { readonly action: "cancel" | "confirm" }
