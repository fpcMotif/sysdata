import "effect-swiftui/runtime"
import * as UiSchema from "@effect/ui/UiSchema"
import { component, defineNativeContainer, defineNativeView, start } from "effect-swiftui"
import * as Schema from "effect/Schema"
import {
  formatBytes, groupItems, isSelectable, keepSelectable, phrase, safeIds, setMembership
} from "./groups"
import {
  type ConfirmEvent, type HostCommand, type HostEvent, type ItemEvent, type OverviewEvent,
  CommandKind, HostCommand as HostCommandSchema, Snapshot
} from "./snapshot"

const phraseKeys = [
  "System Data", "Rescan", "Filter", "Measuring…", "Nothing to reclaim", "No item matches", "Clear",
  "Quit", "Delete %lld items", "Delete %@?", "Delete %lld items?", "Expand %@", "Collapse %@", "Cancel",
  "Delete", "%lld hidden", "Show all", "Deselect", "Grant Full Disk Access once", "Collapse all", "Expand all",
  "Open in a window"
] as const

const Confirmation = Schema.Struct({ ids: Schema.Array(Schema.String), single: Schema.Boolean })

const Model = Schema.Struct({
  snapshot: Schema.NullOr(Snapshot),
  phrases: Schema.Record(Schema.String, Schema.String),
  filter: Schema.String,
  collapsed: Schema.Array(Schema.String),
  selected: Schema.Array(Schema.String),
  confirmation: Schema.NullOr(Confirmation),
  commands: Schema.Array(HostCommandSchema),
  seq: Schema.Number
})
type Model = typeof Model.Type

const Message = UiSchema.TaggedEnum({
  ReceivedSnapshot: { snapshot: Snapshot },
  ReceivedPhrases: { phrases: Schema.Record(Schema.String, Schema.String) },
  HostRanCommand: { seq: Schema.Number },
  ChangedFilter: { text: Schema.String },
  ClickedRescan: {},
  ClickedCategoryChevron: { category: Schema.String },
  ToggledCategory: { category: Schema.String, selected: Schema.Boolean },
  ClickedCollapseAll: {},
  ToggledItem: { id: Schema.String, selected: Schema.Boolean },
  ClickedSelectSafe: {},
  ChosePlan: { ids: Schema.Array(Schema.String) },
  ClickedDeselect: {},
  ClickedDeleteItem: { id: Schema.String },
  ClickedDeleteSelected: {},
  ClickedHideItem: { id: Schema.String },
  ClickedShrinkItem: { id: Schema.String },
  CancelledDeletion: {},
  ConfirmedDeletion: {},
  ClickedShowAll: {},
  ClickedOpenWindow: {},
  ClickedQuit: {}
})
type Message = typeof Message.Type

type HostProps = { readonly commands: readonly HostCommand[]; readonly phrases: readonly string[] }
const Host = defineNativeContainer<HostProps, HostEvent>("SysDataHost")
const Scroll = defineNativeContainer<{ readonly empty: boolean }>("SysDataScroll")
const Card = defineNativeContainer<{ readonly category: string }>("SysDataCard")
const Filter = defineNativeView<{ readonly placeholder: string }, { readonly text: string }>("SysDataFilter")
const Overview = defineNativeView<{ readonly allSafeSelected: boolean }, OverviewEvent>("SysDataOverview")
const Atlas = defineNativeView<{ readonly category: string; readonly scale: number; readonly ids: readonly string[] }>("SysDataAtlas")
const Item = defineNativeView<{ readonly id: string; readonly selected: boolean }, ItemEvent>("SysDataItem")
const Confirm = defineNativeView<{ readonly ids: readonly string[]; readonly title: string; readonly confirmTitle: string }, ConfirmEvent>("SysDataConfirm")

function enqueue(model: Model, kind: typeof CommandKind.Type, ids: readonly string[] = []): Pick<Model, "commands" | "seq"> {
  const seq = model.seq + 1
  return { seq, commands: [...model.commands, { seq, kind, ids }] }
}

function itemsOf(model: Model) {
  return model.snapshot?.items ?? []
}

function selectableIn(model: Model, category: string): string[] {
  return itemsOf(model).filter(item => item.category === category && isSelectable(item)).map(item => item.id)
}

const Panel = component({ name: "SysDataPanel", model: Model, message: Message }).make({
  init: () => ({
    snapshot: null, phrases: {}, filter: "", collapsed: [], selected: [], confirmation: null,
    commands: [], seq: 0
  }),
  update: {
    ReceivedSnapshot: ($, { snapshot }) => $.evolve({ snapshot, selected: keepSelectable($.model.selected, snapshot.items) }),
    ReceivedPhrases: ($, { phrases }) => $.evolve({ phrases }),
    HostRanCommand: ($, { seq }) => $.evolve({ commands: commands => commands.filter(command => command.seq > seq) }),
    ChangedFilter: ($, { text }) => $.evolve({ filter: text }),
    ClickedRescan: ($) => $.model.snapshot?.scanning ? $.model : $.evolve(enqueue($.model, "scan")),
    ClickedCategoryChevron: ($, { category }) =>
      $.evolve({
        collapsed: collapsed =>
          collapsed.includes(category) ? collapsed.filter(c => c !== category) : [...collapsed, category]
      }),
    ToggledCategory: ($, { category, selected }) =>
      $.evolve({ selected: setMembership($.model.selected, selectableIn($.model, category), selected) }),
    ClickedCollapseAll: ($) => {
      const all = groupItems(itemsOf($.model), $.model.filter).map(group => group.category)
      return $.evolve({ collapsed: all.every(c => $.model.collapsed.includes(c)) ? [] : all })
    },
    ToggledItem: ($, { id, selected }) => $.evolve({ selected: setMembership($.model.selected, [id], selected) }),
    ClickedSelectSafe: ($) => {
      const safe = safeIds(itemsOf($.model), $.model.filter)
      const all = safe.every(id => $.model.selected.includes(id))
      return $.evolve({ selected: setMembership($.model.selected, safe, !all) })
    },
    ChosePlan: ($, { ids }) => $.evolve({ selected: keepSelectable(ids, itemsOf($.model)) }),
    ClickedDeselect: ($) => $.evolve({ selected: [] }),
    ClickedDeleteItem: ($, { id }) => $.evolve({ confirmation: { ids: [id], single: true } }),
    ClickedDeleteSelected: ($) =>
      $.model.selected.length === 0 ? $.model : $.evolve({ confirmation: { ids: $.model.selected, single: false } }),
    ClickedHideItem: ($, { id }) => $.evolve(enqueue($.model, "hide", [id])),
    ClickedShrinkItem: ($, { id }) => $.evolve(enqueue($.model, "shrink", [id])),
    CancelledDeletion: ($) => $.evolve({ confirmation: null }),
    ConfirmedDeletion: ($) => {
      const confirmation = $.model.confirmation
      if (confirmation === null) return $.model
      return $.evolve({
        confirmation: null,
        selected: setMembership($.model.selected, confirmation.ids, false),
        ...enqueue($.model, "reclaim", confirmation.ids)
      })
    },
    ClickedShowAll: ($) => $.evolve(enqueue($.model, "unhideAll")),
    ClickedOpenWindow: ($) => $.evolve(enqueue($.model, "openWindow")),
    ClickedQuit: ($) => $.evolve(enqueue($.model, "quit"))
  },
  view: (h, model) => {
    const t = (key: string, ...args: readonly (string | number)[]) => phrase(model.phrases, key, ...args)
    const snapshot = model.snapshot
    const groups = groupItems(snapshot?.items ?? [], model.filter)
    const scale = Math.max(0, ...groups.map(group => group.total))
    const selected = new Set(model.selected)
    const selectedBytes = (snapshot?.items ?? [])
      .filter(item => selected.has(item.id))
      .reduce((sum, item) => sum + (item.size ?? 0), 0)
    const allSafe = safeIds(snapshot?.items ?? [], model.filter)
    const status = snapshot === null ? t("Measuring…")
      : snapshot.scanning ? `${t("Measuring…")} ${snapshot.probesFinished}/${snapshot.probesTotal}`
      : `${formatBytes(snapshot.measured)} · ${formatBytes(snapshot.free)} free`

    const header = h.row.children(
      h.label.prop("value", t("System Data")),
      h.label.prop("value", status),
      h.button.prop("title", t("Rescan")).prop("keyboardShortcut", { key: "r", modifiers: ["command"] })
        .on("press", Message.ClickedRescan())
    )

    const notices = [
      snapshot !== null && !snapshot.fullDiskAccess ? h.label.key("access").prop("value", t("Grant Full Disk Access once")) : null,
      snapshot?.notice ? h.label.key("notice").prop("value", snapshot.notice) : null,
      snapshot?.error ? h.label.key("error").prop("value", snapshot.error) : null
    ].filter(notice => notice !== null)

    const confirmation = model.confirmation
    const confirm = confirmation === null ? [] : [
      Confirm<Message>({
        ids: confirmation.ids,
        title: confirmation.single
          ? t("Delete %@?", snapshot?.items.find(item => item.id === confirmation.ids[0])?.name ?? "")
          : t("Delete %lld items?", confirmation.ids.length),
        confirmTitle: confirmation.single ? t("Delete") : t("Delete %lld items", confirmation.ids.length)
      }, event => event.action === "confirm" ? Message.ConfirmedDeletion() : Message.CancelledDeletion()).key("confirm")
    ]

    const cards = groups.map(group => {
      const open = !model.collapsed.includes(group.category)
      const selectable = group.items.filter(isSelectable).map(item => item.id)
      return Card<Message>({ category: group.category }).key(group.category).children(
        h.row.children(
          h.button.prop("title", open ? "▾" : "▸")
            .prop("accessibilityIdentifier", open ? t("Collapse %@", group.title) : t("Expand %@", group.title))
            .on("press", Message.ClickedCategoryChevron({ category: group.category })),
          h.checkbox.prop("title", group.title)
            .prop("checked", selectable.length > 0 && selectable.every(id => selected.has(id)))
            .on("change", value => Message.ToggledCategory({ category: group.category, selected: value })),
          h.label.prop("value", group.measurable ? formatBytes(group.total) : "—")
        ),
        Atlas<Message>({ category: group.category, scale, ids: group.items.map(item => item.id) }),
        ...(open ? group.items.map(item =>
          Item<Message>({ id: item.id, selected: selected.has(item.id) }, event => {
            switch (event.action) {
              case "toggle": return Message.ToggledItem({ id: item.id, selected: event.selected ?? false })
              case "delete": return Message.ClickedDeleteItem({ id: item.id })
              case "hide": return Message.ClickedHideItem({ id: item.id })
              case "shrink": return Message.ClickedShrinkItem({ id: item.id })
            }
          }).key(item.id)
        ) : [])
      )
    })

    const content = snapshot === null || (groups.length === 0 && model.filter === "")
      ? [h.label.key("empty").prop("value", snapshot === null || snapshot.scanning ? t("Measuring…") : t("Nothing to reclaim"))]
      : groups.length === 0
      ? [h.row.key("nomatch").children(
          h.label.prop("value", t("No item matches")),
          h.button.prop("title", t("Clear")).on("press", Message.ChangedFilter({ text: "" }))
        )]
      : [
          Overview<Message>({ allSafeSelected: allSafe.length > 0 && allSafe.every(id => selected.has(id)) }, event =>
            event.action === "plan" ? Message.ChosePlan({ ids: event.ids }) : Message.ClickedSelectSafe()).key("overview"),
          Scroll<Message>({ empty: false }).key("list").children(...cards)
        ]

    const footer = h.row.children(
      ...(model.selected.length > 0 ? [
        h.button.key("delete").prop("title", `${t("Delete %lld items", model.selected.length)} · ${formatBytes(selectedBytes)}`)
          .prop("keyboardShortcut", { key: "return", modifiers: ["command"] })
          .on("press", Message.ClickedDeleteSelected()),
        h.button.key("deselect").prop("title", t("Deselect")).on("press", Message.ClickedDeselect())
      ] : []),
      ...(snapshot !== null && snapshot.hiddenCount > 0 ? [
        h.label.key("hidden").prop("value", t("%lld hidden", snapshot.hiddenCount)),
        h.button.key("showall").prop("title", t("Show all")).on("press", Message.ClickedShowAll())
      ] : []),
      h.button.key("collapse").prop("title", groups.every(g => model.collapsed.includes(g.category)) ? t("Expand all") : t("Collapse all"))
        .on("press", Message.ClickedCollapseAll()),
      h.button.key("window").prop("title", t("Open in a window")).on("press", Message.ClickedOpenWindow()),
      h.button.key("quit").prop("title", t("Quit")).prop("keyboardShortcut", { key: "q", modifiers: ["command"] })
        .on("press", Message.ClickedQuit())
    )

    return Host<Message>({ commands: model.commands, phrases: phraseKeys }, event => {
      if (event.snapshot !== undefined) return Message.ReceivedSnapshot({ snapshot: event.snapshot })
      if (event.phrases !== undefined) return Message.ReceivedPhrases({ phrases: event.phrases })
      if (event.ack !== undefined) return Message.HostRanCommand({ seq: event.ack })
      return undefined
    }).children(
      header,
      Filter<Message>({ placeholder: t("Filter") }, ({ text }) => Message.ChangedFilter({ text })),
      ...notices,
      ...confirm,
      ...content,
      footer
    )
  }
})

start(Panel, {})
