import { Command, UiSchema } from "@effect/ui"
import { Html } from "@effect/ui/html"
import * as Schema from "effect/Schema"
import {
  formatBytes, groupItems, isSelectable, keepSelectable, safeIds, setMembership
} from "../groups"
import { type ScanItem, Snapshot } from "../snapshot"
import { PlanClean, Scan } from "./helper"

const atlasUnits = 80

const Confirmation = Schema.Struct({ ids: Schema.Array(Schema.String), single: Schema.Boolean })

export const PanelModel = Schema.Struct({
  snapshot: Schema.NullOr(Snapshot),
  scanning: Schema.Boolean,
  filter: Schema.String,
  collapsed: Schema.Array(Schema.String),
  selected: Schema.Array(Schema.String),
  confirmation: Schema.NullOr(Confirmation),
  notice: Schema.NullOr(Schema.String)
})
type PanelModel = typeof PanelModel.Type

export const PanelMessage = UiSchema.TaggedEnum({
  ReceivedSnapshot: { snapshot: Snapshot },
  ReceivedCleanPlan: { plan: Schema.String },
  HelperFailed: { reason: Schema.String },
  ChangedFilter: { text: Schema.String },
  ClickedRescan: {},
  ClickedCategoryChevron: { category: Schema.String },
  ToggledCategory: { category: Schema.String, selected: Schema.Boolean },
  ClickedCollapseAll: {},
  ToggledItem: { id: Schema.String, selected: Schema.Boolean },
  ClickedSelectSafe: {},
  ClickedDeselect: {},
  ClickedDeleteItem: { id: Schema.String },
  ClickedDeleteSelected: {},
  CancelledDeletion: {},
  ConfirmedDeletion: {},
  DismissedNotice: {},
  ClickedQuit: {}
})

export const PanelEvent = UiSchema.TaggedEnum({
  Measured: { bytes: Schema.NullOr(Schema.Number) },
  Quit: {}
})
export type PanelEvent = typeof PanelEvent.Type

const scan = Scan.make().pipe(Command.match({
  onSuccess: snapshot => PanelMessage.ReceivedSnapshot({ snapshot }),
  onFailure: reason => PanelMessage.HelperFailed({ reason })
}))

const planClean = PlanClean.make().pipe(Command.match({
  onSuccess: plan => PanelMessage.ReceivedCleanPlan({ plan }),
  onFailure: reason => PanelMessage.HelperFailed({ reason })
}))

function itemsOf(model: PanelModel): readonly ScanItem[] {
  return model.snapshot?.items ?? []
}

function selectableIn(model: PanelModel, category: string): string[] {
  return itemsOf(model).filter(item => item.category === category && isSelectable(item)).map(item => item.id)
}

const safetyLabel = { safe: "Safe", review: "Review", manual: "Manual" } as const

export const MacosPanel = Html.component({
  name: "SysDataMacosPanel",
  model: PanelModel,
  message: PanelMessage,
  events: PanelEvent
}).make({
  init: $ =>
    $.set({
      snapshot: null, scanning: true, filter: "", collapsed: [], selected: [], confirmation: null, notice: null
    }).run(scan),
  update: {
    ReceivedSnapshot: ($, { snapshot }) =>
      $.evolve({ snapshot, scanning: false, selected: keepSelectable($.model.selected, snapshot.items) })
        .emit(PanelEvent.Measured({ bytes: snapshot.measured })),
    ReceivedCleanPlan: ($, { plan }) => $.evolve({ notice: plan }),
    HelperFailed: ($, { reason }) => $.evolve({ scanning: false, notice: reason }),
    ChangedFilter: ($, { text }) => $.evolve({ filter: text }),
    ClickedRescan: $ =>
      $.model.scanning ? $.model : $.evolve({ scanning: true }).emit(PanelEvent.Measured({ bytes: null })).run(scan),
    ClickedCategoryChevron: ($, { category }) =>
      $.evolve({
        collapsed: collapsed =>
          collapsed.includes(category) ? collapsed.filter(c => c !== category) : [...collapsed, category]
      }),
    ToggledCategory: ($, { category, selected }) =>
      $.evolve({ selected: setMembership($.model.selected, selectableIn($.model, category), selected) }),
    ClickedCollapseAll: $ => {
      const all = groupItems(itemsOf($.model), $.model.filter).map(group => group.category)
      return $.evolve({ collapsed: all.every(c => $.model.collapsed.includes(c)) ? [] : all })
    },
    ToggledItem: ($, { id, selected }) => $.evolve({ selected: setMembership($.model.selected, [id], selected) }),
    ClickedSelectSafe: $ => {
      const safe = safeIds(itemsOf($.model), $.model.filter)
      const all = safe.every(id => $.model.selected.includes(id))
      return $.evolve({ selected: setMembership($.model.selected, safe, !all) })
    },
    ClickedDeselect: $ => $.evolve({ selected: [] }),
    ClickedDeleteItem: ($, { id }) => $.evolve({ confirmation: { ids: [id], single: true } }),
    ClickedDeleteSelected: $ =>
      $.model.selected.length === 0 ? $.model : $.evolve({ confirmation: { ids: $.model.selected, single: false } }),
    CancelledDeletion: $ => $.evolve({ confirmation: null }),
    ConfirmedDeletion: $ =>
      $.model.confirmation === null
        ? $.model
        : $.evolve({ confirmation: null, notice: "Planning the clean…" }).run(planClean),
    DismissedNotice: $ => $.evolve({ notice: null }),
    ClickedQuit: $ => $.emit(PanelEvent.Quit())
  },
  view: (h, model) => {
    const snapshot = model.snapshot
    const items = snapshot?.items ?? []
    const groups = groupItems(items, model.filter)
    const scale = Math.max(0, ...groups.map(group => group.total))
    const selected = new Set(model.selected)
    const selectedBytes = items.filter(item => selected.has(item.id)).reduce((sum, item) => sum + (item.size ?? 0), 0)
    const allSafe = safeIds(items, model.filter)
    const safeBytes = items.filter(item => allSafe.includes(item.id)).reduce((sum, item) => sum + (item.size ?? 0), 0)
    const allSafeSelected = allSafe.length > 0 && allSafe.every(id => selected.has(id))
    const status = snapshot === null || model.scanning
      ? "Measuring…"
      : `${formatBytes(snapshot.measured)} · ${formatBytes(snapshot.free)} free`

    const smallButton = "px-2 py-1 rounded-lg bg-secondary text-secondary-foreground text-xs font-semibold"

    const header = h.div.class("flex flex-row items-center justify-between gap-2").children(
      h.div.class("flex flex-col flex-1 gap-1").children(
        h.h2.class("text-base font-bold text-foreground").children("System Data"),
        h.span.id("status").class("text-xs text-muted-foreground").children(status)
      ),
      h.button.id("rescan").attr("type", "button").class(smallButton)
        .on("click", PanelMessage.ClickedRescan()).children("Rescan")
    )

    const filter = h.input.id("filter").attr("placeholder", "Filter").class("w-full text-sm")
      .value(model.filter).on("input", ({ value }) => PanelMessage.ChangedFilter({ text: value }))

    const notice = model.notice === null ? [] : [
      h.div.key("notice").class("flex flex-col gap-2 p-3 rounded-xl bg-card border border-border").children(
        h.p.id("notice").class("text-xs text-foreground").children(model.notice),
        h.button.attr("type", "button").class(smallButton).on("click", PanelMessage.DismissedNotice()).children("OK")
      )
    ]

    const confirmation = model.confirmation
    const confirmTitle = confirmation === null ? ""
      : confirmation.single
      ? `Delete ${items.find(item => item.id === confirmation.ids[0])?.name ?? ""}?`
      : `Delete ${confirmation.ids.length} items?`
    const confirm = h.dialog.id("confirm").modal(confirmation !== null)
      .class("p-0 rounded-2xl bg-card text-card-foreground border border-border w-full")
      .on("cancel", PanelMessage.CancelledDeletion())
      .children(
        h.div.class("flex flex-col gap-3 p-5").children(
          h.h2.class("text-base font-bold text-foreground").children(confirmTitle),
          h.p.class("text-xs text-muted-foreground")
            .children("The helper prints its clean plan. Nothing is deleted."),
          h.div.class("flex flex-row items-center justify-end gap-2").children(
            h.button.attr("type", "button").class(smallButton)
              .on("click", PanelMessage.CancelledDeletion()).children("Cancel"),
            h.button.id("confirm-delete").attr("type", "button")
              .class("px-3 py-1 rounded-lg bg-primary text-primary-foreground text-xs font-semibold")
              .on("click", PanelMessage.ConfirmedDeletion()).children("Delete")
          )
        )
      )

    const overview = h.div.key("overview").class("flex flex-row items-center justify-between gap-2").children(
      h.span.class("text-xs text-muted-foreground").children(`Safe to delete: ${formatBytes(safeBytes)}`),
      h.button.id("select-safe").attr("type", "button").class(smallButton)
        .on("click", PanelMessage.ClickedSelectSafe())
        .children(allSafeSelected ? "Deselect Safe" : "Select Safe")
    )

    const itemRow = (item: ScanItem) => {
      const selectable = isSelectable(item)
      return h.div.key(item.id).class("flex flex-row items-center gap-2 py-1").children(
        h.button.attr("type", "button").attr("aria-label", item.name).class("w-6 text-sm")
          .on("click", PanelMessage.ToggledItem({ id: item.id, selected: !selected.has(item.id) }))
          .children(!selectable ? "–" : selected.has(item.id) ? "☑" : "☐"),
        h.span.class("flex-1 text-xs text-foreground").children(item.name),
        h.span.class("text-xs text-muted-foreground").children(item.size === null ? "—" : formatBytes(item.size)),
        h.span.class("text-xs text-muted-foreground").children(safetyLabel[item.safety]),
        ...(selectable ? [
          h.button.attr("type", "button").attr("aria-label", `Delete ${item.name}`).class(smallButton)
            .on("click", PanelMessage.ClickedDeleteItem({ id: item.id })).children("✕")
        ] : [])
      )
    }

    const cards = groups.map(group => {
      const open = !model.collapsed.includes(group.category)
      const selectable = group.items.filter(isSelectable).map(item => item.id)
      const checked = selectable.length > 0 && selectable.every(id => selected.has(id))
      const fraction = scale === 0 ? 0 : group.total / scale
      return h.section.key(group.category).class("flex flex-col gap-1 p-3 rounded-xl bg-card border border-border").children(
        h.div.class("flex flex-row items-center gap-2").children(
          h.button.attr("type", "button").attr("aria-label", `${open ? "Collapse" : "Expand"} ${group.title}`)
            .class("w-6 text-sm").on("click", PanelMessage.ClickedCategoryChevron({ category: group.category }))
            .children(open ? "▾" : "▸"),
          h.button.attr("type", "button").class("flex-1 text-left text-sm font-semibold text-foreground")
            .on("click", PanelMessage.ToggledCategory({ category: group.category, selected: !checked }))
            .children(`${checked ? "☑" : "☐"} ${group.title}`),
          h.span.class("text-xs font-semibold text-foreground")
            .children(group.measurable ? formatBytes(group.total) : "—")
        ),
        h.div.class(`h-1 rounded-full bg-primary w-${(fraction * atlasUnits).toFixed(1)}`),
        ...(open ? group.items.map(itemRow) : [])
      )
    })

    const content = snapshot === null || (groups.length === 0 && model.filter === "")
      ? [h.p.key("empty").class("py-6 text-center text-sm text-muted-foreground")
          .children(snapshot === null || model.scanning ? "Measuring…" : "Nothing to reclaim")]
      : groups.length === 0
      ? [h.div.key("nomatch").class("flex flex-row items-center justify-between gap-2").children(
          h.span.class("text-sm text-muted-foreground").children("No item matches"),
          h.button.attr("type", "button").class(smallButton)
            .on("click", PanelMessage.ChangedFilter({ text: "" })).children("Clear")
        )]
      : [overview, h.div.key("list").id("list").class("flex flex-col gap-2").children(...cards)]

    const footer = h.div.class("flex flex-row items-center gap-2").children(
      ...(model.selected.length > 0 ? [
        h.button.key("delete").id("delete-selected").attr("type", "button")
          .class("px-2 py-1 rounded-lg bg-primary text-primary-foreground text-xs font-semibold")
          .on("click", PanelMessage.ClickedDeleteSelected())
          .children(`Delete ${model.selected.length} items · ${formatBytes(selectedBytes)}`),
        h.button.key("deselect").attr("type", "button").class(smallButton)
          .on("click", PanelMessage.ClickedDeselect()).children("Deselect")
      ] : []),
      h.button.key("collapse").attr("type", "button").class(smallButton)
        .on("click", PanelMessage.ClickedCollapseAll())
        .children(groups.every(g => model.collapsed.includes(g.category)) ? "Expand all" : "Collapse all"),
      h.button.key("quit").id("quit").attr("type", "button").class(smallButton)
        .on("click", PanelMessage.ClickedQuit()).children("Quit")
    )

    return h.main.class("flex flex-col gap-3 p-3 bg-background text-foreground w-full").children(
      header,
      filter,
      ...notice,
      ...content,
      footer,
      confirm
    )
  }
})
