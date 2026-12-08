import { MacosHost } from "@nstudio/nativescript-effect-ui/macos"
import * as Layer from "effect/Layer"
import { formatBytes } from "../groups"
import { PlanClean, Scan } from "./helper"
import { MacosPanel, type PanelEvent } from "./panel"
import { attachStatusItem, type StatusItem } from "./statusItem"

const capturePath = process.argv.find(arg => arg.startsWith("--capture="))?.slice("--capture=".length)

let statusItem: StatusItem | undefined
let statusTitle = "SD …"
let captureWhenMeasured: (() => void) | undefined

function titleFor(bytes: number | null): string {
  return bytes === null ? "SD …" : `SD ${formatBytes(bytes)}`
}

await MacosHost.run(MacosPanel, {}, {
  title: "System Data",
  width: 420,
  height: 620,
  appearance: "system",
  layer: Layer.mergeAll(Scan.layer, PlanClean.layer),
  onEmit: (event: PanelEvent) => {
    if (event._tag === "Quit") process.exit(0)
    if (event._tag === "Measured") {
      statusTitle = titleFor(event.bytes)
      statusItem?.setTitle(statusTitle)
      if (event.bytes !== null) captureWhenMeasured?.()
    }
  },
  onReady: ({ window, capture, exit }) => {
    statusItem = attachStatusItem(window)
    statusItem.setTitle(statusTitle)
    if (capturePath !== undefined) {
      captureWhenMeasured = () => setTimeout(() => {
        capture(capturePath)
        statusItem?.capture(capturePath.replace(/\.png$/, "-status.png"))
        exit()
      }, 600)
    }
  }
})
