import { expect, test } from "bun:test"
import { groupItems } from "../groups"
import { snapshotFromScan } from "./inventory"

const scanOutput = JSON.stringify({
  generatedAt: "2026-12-08T12:00:00Z",
  freeBytes: 50_000_000_000,
  purgeableBytes: 0,
  totalBytes: 3_000_000_000,
  items: [
    {
      id: "npm-cache", category: "packages", name: "npm cache", detail: "~/.npm", sizeBytes: 2_000_000_000,
      safety: "safe", manual: false, path: "/Users/me/.npm", lastModified: null, idleDays: null, plan: [],
      needsAdministrator: false
    },
    {
      id: "snapshots", category: "snapshots", name: "Local snapshots", detail: "", sizeBytes: null,
      safety: "manual", manual: true, path: null, lastModified: null, idleDays: null
    },
    {
      id: "pip-cache", category: "packages", name: "pip cache", detail: "", sizeBytes: 1_000_000_000,
      safety: "review", manual: false, path: null, lastModified: null, idleDays: 3
    }
  ]
})

test("a sysdata-scan inventory becomes the panel snapshot", () => {
  const snapshot = snapshotFromScan(scanOutput)
  expect(snapshot.measured).toBe(3_000_000_000)
  expect(snapshot.free).toBe(50_000_000_000)
  expect(snapshot.scanning).toBe(false)
  expect(snapshot.items[0]).toEqual({
    id: "npm-cache", name: "npm cache", category: "packages", categoryTitle: "Package managers",
    safety: "safe", size: 2_000_000_000, manual: false, busy: false
  })
  expect(groupItems(snapshot.items, "").map(group => [group.title, group.total, group.measurable])).toEqual([
    ["Package managers", 3_000_000_000, true],
    ["Time Machine snapshots", 0, false]
  ])
})

test("a category the panel does not know keeps its raw name as the title", () => {
  const snapshot = snapshotFromScan(JSON.stringify({
    freeBytes: 0, totalBytes: 1,
    items: [{ id: "x", category: "future", name: "x", sizeBytes: 1, safety: "safe", manual: false }]
  }))
  expect(snapshot.items[0]?.categoryTitle).toBe("future")
})

test("scan output that is not an inventory is refused", () => {
  expect(() => snapshotFromScan(JSON.stringify({ items: "none" }))).toThrow()
  expect(() => snapshotFromScan("not json")).toThrow()
})
