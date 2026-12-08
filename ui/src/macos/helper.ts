import { Command } from "@effect/ui"
import * as Effect from "effect/Effect"
import * as Schema from "effect/Schema"
import { Snapshot } from "../snapshot"
import { snapshotFromScan } from "./inventory"

const helperPath = process.env["SYSDATA_SCAN"] ?? "sysdata-scan"

function runHelper(args: readonly string[]): Effect.Effect<string, string> {
  return Effect.tryPromise({
    try: async () => {
      const child = Bun.spawn([helperPath, ...args], { stdout: "pipe", stderr: "pipe" })
      const [stdout, stderr, code] = await Promise.all([
        new Response(child.stdout).text(),
        new Response(child.stderr).text(),
        child.exited
      ])
      if (code !== 0) throw new Error(stderr.trim() || `${helperPath} exited with code ${code}`)
      return stdout
    },
    catch: error => error instanceof Error ? error.message : String(error)
  })
}

export class Scan extends Command.Service<Scan>()("sysdata/Scan", {
  success: Snapshot,
  error: Schema.String
}) {
  static readonly layer = this.toLayer(() =>
    runHelper([]).pipe(Effect.flatMap(json =>
      Effect.try({ try: () => snapshotFromScan(json), catch: error => `Unreadable scan output: ${String(error)}` })
    ))
  )
}

export class PlanClean extends Command.Service<PlanClean>()("sysdata/PlanClean", {
  success: Schema.String,
  error: Schema.String
}) {
  static readonly layer = this.toLayer(() => runHelper(["--clean"]))
}
