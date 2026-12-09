import { Story } from "@effect/ui/testing"
import { expect, test } from "bun:test"
import type { Snapshot } from "../snapshot"
import { PlanClean, Scan } from "./helper"
import { MacosPanel, PanelEvent, PanelMessage } from "./panel"

const snapshot: Snapshot = {
  scanning: false, hasScanned: true, phase: "done", probesFinished: 0, probesTotal: 0, fullDiskAccess: true,
  measured: 3_000, free: 9_000, capacity: 0, hiddenCount: 0, notice: null, error: null,
  items: [
    { id: "npm", name: "npm cache", category: "packages", categoryTitle: "Package managers", safety: "safe", size: 2_000, manual: false, busy: false },
    { id: "snap", name: "Snapshots", category: "snapshots", categoryTitle: "Time Machine snapshots", safety: "manual", size: 1_000, manual: true, busy: false }
  ]
}

test("the panel scans on open and reports the measured total to the status item", () => {
  const story = Story.start(MacosPanel, {}).expectExact(Scan).resolve(Scan, snapshot)
    .emitted(PanelEvent.Measured({ bytes: 3_000 }))
  expect(story.model.snapshot?.items.map(item => item.id)).toEqual(["npm", "snap"])
  expect(story.model.scanning).toBe(false)
})

test("a confirmed delete only asks the helper for its clean plan", () => {
  const story = Story.start(MacosPanel, {}).resolve(Scan, snapshot).emitted(PanelEvent.Measured({ bytes: 3_000 }))
    .send(PanelMessage.ClickedSelectSafe())
    .send(PanelMessage.ClickedDeleteSelected())
    .send(PanelMessage.ConfirmedDeletion())
    .expectExact(PlanClean)
    .resolve(PlanClean, "1 Safe items, 2 kB:\n\nDry run: nothing was deleted.")
  expect(story.model.selected).toEqual(["npm"])
  expect(story.model.notice).toContain("Dry run")
})

test("a helper failure ends the scan and shows the reason", () => {
  const story = Story.start(MacosPanel, {}).fail(Scan, "sysdata-scan exited with code 2")
  expect(story.model.scanning).toBe(false)
  expect(story.model.notice).toBe("sysdata-scan exited with code 2")
})
