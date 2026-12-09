// `sysdata --json`: the whole inventory for scripts, largest first, in the
// same shape as the Swift and Zig builds so they compare line by line.
import { type Item, bySize, bytesOf, idleDays, isManual } from "./item.ts";
import type { DiskSpace } from "./sys.ts";
import { iso8601 } from "./time.ts";

function str(s: string): string {
  return JSON.stringify(s);
}

export function inventory(items: Item[], space: DiskSpace, now: number): string {
  const sorted = [...items].sort(bySize);
  let total = 0;
  for (const i of sorted) total += bytesOf(i);
  const rows = sorted.map((i) => {
    const days = idleDays(i, now);
    return (
      `{"id": ${str(i.id)}, "category": ${str(i.category)}, "name": ${str(i.name)}, "detail": ${str(i.detail)}, ` +
      `"sizeBytes": ${i.size === null ? "null" : String(i.size)}, "safety": ${str(i.safety)}, ` +
      `"manual": ${isManual(i.action) ? "true" : "false"}, "path": ${i.reveal === null ? "null" : str(i.reveal)}, ` +
      `"lastModified": ${i.modified === null ? "null" : str(iso8601(i.modified))}, ` +
      `"idleDays": ${days === null ? "null" : String(days)}}`
    );
  });
  return (
    `{"generatedAt": ${str(iso8601(now))}, "freeBytes": ${space.free}, "purgeableBytes": ${space.purgeable}, ` +
    `"totalBytes": ${total}, "items": [${rows.join(",")}]}`
  );
}
