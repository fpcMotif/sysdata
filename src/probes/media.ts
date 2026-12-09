// Virtual machines, plus the caches professional media apps keep inside
// their libraries and projects.
import { type Item, type Safety, bySize } from "../item.ts";
import { MB, type Scan, nameOf } from "../scan.ts";
import * as sys from "../sys.ts";

const vmSources = [
  { relative: "Library/Containers/com.apple.mail/Data/Library/Virtual Machines/compacted", app: "Mail" },
  { relative: "Library/Containers/com.apple.sharekit.mail.compose/Data/Library/Virtual Machines/compacted", app: "Mail" },
  { relative: "Library/Group Containers/J7Q8627H8P.developer.itunes", app: "Apple Developer" },
  { relative: "Library/Containers/com.apple.dt.Xcode", app: "Xcode" },
  { relative: "Library/Containers/com.apple.VoiceMemos", app: "Voice Memos" },
  { relative: "Library/Containers/UBF8T346G9.com.microsoft.onenotemac", app: "OneNote" },
  { relative: "Library/Containers/UBF8T346G9.ms-onenote", app: "OneNote" },
  { relative: "Library/Containers/com.apple.dt.Xcode/Library", app: "Xcode" },
];

export function virtualMachines(s: Scan): Item[] {
  const out: Item[] = [];
  if (!s.env.system) return out;
  for (const source of vmSources) {
    for (const entry of sys.children(s.at(source.relative))) {
      const path = entry.path;
      const name = nameOf(path);
      const ok =
        name.endsWith(".chatbundle") ||
        name.endsWith(".photoslibrary") ||
        name.endsWith(".migratedPhotosLibrary") ||
        name.endsWith(".bundle");
      if (!ok) continue;
      const found = s.dirItem(
        `vm-${path}`,
        "vms",
        `${source.app} virtual machine`,
        `${source.app} keeps an APFS virtual machine, rebuilt on the fly from your data.`,
        path,
        "review",
        { kind: "remove_paths", paths: [path] },
        50 * MB,
      );
      if (found !== null) out.push(found);
    }
  }
  out.sort(bySize);
  return out;
}

const mediaCache: { suffix: string; name: string; detail: string; safety: Safety }[] = [
  {
    suffix: "Library/Application Support/ProApps/Render Files",
    name: "ProApps render files",
    detail: "Final Cut Pro and Motion render files.",
    safety: "review",
  },
  {
    suffix: "Library/Application Support/Compressor/Cache",
    name: "Compressor cache",
    detail: "Compressor temporary media.",
    safety: "safe",
  },
  {
    suffix: "Library/Application Support/ProApps/Event Cache",
    name: "ProApps event cache",
    detail: "Final Cut Pro and Motion thumbnails and metadata.",
    safety: "safe",
  },
  {
    suffix: "Library/Caches/Final Cut Pro",
    name: "Final Cut Pro caches",
    detail: "Final Cut Pro temporary media.",
    safety: "safe",
  },
  { suffix: "Library/Caches/Motion", name: "Motion cache", detail: "Motion thumbnails.", safety: "safe" },
  {
    suffix: "Library/Caches/a52ff2ca-1c24-4b86-9c82-92d399b6b9be",
    name: "Final Cut Pro browser cache",
    detail: "Final Cut Pro thumbnails.",
    safety: "safe",
  },
  {
    suffix: "Library/Caches/com.apple.motion",
    name: "Motion cache",
    detail: "Motion thumbnails.",
    safety: "safe",
  },
  {
    suffix: "Library/Application Support/Motion/Managed Cache",
    name: "Motion managed cache",
    detail: "Motion thumbnails and rendered media.",
    safety: "safe",
  },
  {
    suffix: "Library/Application Support/Logic/Apple Loops Index",
    name: "Logic loops index",
    detail: "The Apple Loops index, rebuilt after loops are reindexed.",
    safety: "safe",
  },
  {
    suffix: "Library/Application Support/MobileSync/Backup.tmp",
    name: "iPhone backup temp",
    detail: "An interrupted iOS backup.",
    safety: "safe",
  },
  {
    suffix: "Library/Application Support/Caches/Blackmagic Design/Fusion",
    name: "Fusion cache",
    detail: "Fusion temporary media.",
    safety: "safe",
  },
  {
    suffix: "Library/Application Support/Blackmagic Design/Fusion/Caches",
    name: "Fusion cache",
    detail: "Fusion temporary media.",
    safety: "safe",
  },
  {
    suffix: "Library/Application Support/DaVinci Resolve/support/resolve cache",
    name: "DaVinci Resolve cache",
    detail: "Optimised and render media.",
    safety: "review",
  },
  {
    suffix: "Library/Application Support/DaVinci Resolve/support/Fusion/Caches",
    name: "Fusion cache in Resolve",
    detail: "Fusion temporary media.",
    safety: "safe",
  },
  {
    suffix: "Library/Caches/Adobe",
    name: "Adobe caches",
    detail: "Premiere, After Effects, Media Encoder and Lightroom temporary media.",
    safety: "safe",
  },
  {
    suffix: "Library/Application Support/Adobe/Camera Raw",
    name: "Camera Raw cache",
    detail: "Lightroom previews and Camera Raw cache.",
    safety: "safe",
  },
];

export function appCaches(s: Scan): Item[] {
  const out: Item[] = [];
  for (const entry of mediaCache) {
    const path = `${s.home}/${entry.suffix}`;
    const found = s.dirItem(
      `media-${entry.suffix}`,
      "apps",
      entry.name,
      entry.detail,
      path,
      entry.safety,
      { kind: "empty_directories", dirs: [path] },
      20 * MB,
    );
    if (found !== null) out.push(found);
  }
  // A .fcpbundle is both a project and its render cache. If the render
  // cache inside it is missing, the library is what gets measured, so
  // Finder shows almost all of it: render it before deleting.
  if (s.env.fullDiskAccess) {
    for (const top of ["Movies", "Documents"]) {
      for (const entry of sys.children(s.at(top))) {
        const path = entry.path;
        if (!nameOf(path).endsWith(".fcpbundle")) continue;
        const found = s.dirItem(
          `media-render-${path}`,
          "apps",
          "Final Cut render files",
          "Projects with a render cache are missing from this list and the project size in Finder counts render media. Empty the render cache from inside Final Cut Pro; it has no cache folder of its own.",
          path,
          "review",
          { kind: "manual", text: "Open the library in Final Cut Pro and use File > Delete Generated Library Render Files." },
          100 * MB,
        );
        if (found !== null) out.push(found);
      }
    }
  }
  out.sort(bySize);
  return out;
}
