import AppKit
import LoomCompiler
import LoomCore
import LoomUI
import SwiftUI

struct LoomPanelView: NSViewRepresentable {
    let model: ScanModel

    func makeCoordinator() -> LoomPanel { LoomPanel(model: model) }
    func makeNSView(context: Context) -> LoomView { context.coordinator.view }
    func updateNSView(_ view: LoomView, context: Context) {}
}

@MainActor
final class LoomPanel {
    static let size = NSSize(width: 460, height: 640)

    static let library = LoomLibrary(name: "sysdata", summary: "The scan, the selection and the delete of System Data Unpacked.", functions: [
        LoomFunction("panel", kind: .source, access: .app, summary: "The scan state and the listed rows, republished on every change."),
        LoomFunction("filterText", kind: .source, access: .app, summary: "The filter text, republished when either surface changes it."),
        LoomFunction("scan", kind: .action, access: .app, summary: "Starts a scan unless one is running."),
        LoomFunction("toggle", ["id"], kind: .action, access: .app, summary: "Ticks or unticks one item; shift extends from the last tick."),
        LoomFunction("toggleCategory", ["id"], kind: .action, access: .app, summary: "Ticks or unticks every selectable item of a category."),
        LoomFunction("fold", ["id"], kind: .action, access: .app, summary: "Folds a category shut or opens it."),
        LoomFunction("filter", ["text"], kind: .action, access: .app, summary: "Narrows the list to items that match the text."),
        LoomFunction("deselect", kind: .action, access: .app, summary: "Unticks the selection. It deletes nothing."),
        LoomFunction("delete", kind: .async, access: .app, returnType: "Bool", summary: "Asks for the Mac's check when set, then deletes the selection. Returns false when the check was cancelled."),
        LoomFunction("dismiss", kind: .action, access: .app, summary: "Clears the notice and the error."),
        LoomFunction("openAccessSettings", kind: .action, access: .app, summary: "Opens the Full Disk Access pane of System Settings."),
        LoomFunction("openWindow", kind: .action, access: .app, summary: "Opens the app window with history, projects and settings."),
        LoomFunction("quit", kind: .action, access: .app, summary: "Quits the app."),
    ])

    let libraries = LoomLibraries([LoomPanel.library]).merged(with: .standard)
    private(set) lazy var view: LoomView = {
        var context = LoomUIContext(theme: Self.theme(for: NSApplication.shared.effectiveAppearance), localize: { key in
            String(localized: String.LocalizationValue(key), bundle: .resources)
        })
        context.libraries = libraries
        let url = Bundle.resources.url(forResource: "Panel", withExtension: "loom")!
        let document = try! LoomCompiler.compile(String(contentsOf: url, encoding: .utf8), libraries: libraries, trust: .app)
        return LoomView(document: document, context: context, frame: NSRect(origin: .zero, size: Self.size), trust: .app)
    }()
    private let model: ScanModel
    private var publish: ((Value) -> Void)?
    private var publishFilter: ((Value) -> Void)?
    private var appearance: NSKeyValueObservation?

    init(model: ScanModel) {
        self.model = model
        implement(libraries)
        _ = view
        appearance = NSApplication.shared.observe(\.effectiveAppearance, options: [.new]) { [weak self] app, _ in
            MainActor.assumeIsolated { self?.view.theme = Self.theme(for: app.effectiveAppearance) }
        }
    }

    private static func theme(for appearance: NSAppearance) -> LoomTheme {
        appearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua ? .dark : .light
    }

    private func implement(_ libraries: LoomLibraries) {
        libraries.implementSource("sysdata.panel") { [weak self] _, _, emit in
            MainActor.assumeIsolated {
                self?.publish = emit
                self?.republish()
            }
            return { [weak self] in MainActor.assumeIsolated { self?.publish = nil } }
        }
        libraries.implementSource("sysdata.filterText") { [weak self] _, _, emit in
            MainActor.assumeIsolated {
                self?.publishFilter = emit
                self?.republishFilter()
            }
            return { [weak self] in MainActor.assumeIsolated { self?.publishFilter = nil } }
        }
        action(libraries, "scan") { panel, _ in
            Task { await panel.model.scan() }
        }
        action(libraries, "toggle") { panel, args in
            guard let id = args.first?.asString, let item = panel.model.visibleItems.first(where: { $0.id == id }) else { return }
            panel.model.setSelection(
                item,
                selected: !panel.model.selectedIDs.contains(id),
                extendingRange: NSEvent.modifierFlags.contains(.shift),
                selectableItems: panel.model.rangeSelectableItems
            )
        }
        action(libraries, "toggleCategory") { panel, args in
            guard let category = args.first?.asString.flatMap(StorageCategory.init(rawValue:)) else { return }
            panel.model.setSelection(category, selected: !panel.model.isCategorySelected(category))
        }
        action(libraries, "fold") { panel, args in
            guard let category = args.first?.asString.flatMap(StorageCategory.init(rawValue:)) else { return }
            if panel.model.collapsedCategories.contains(category) {
                panel.model.collapsedCategories.remove(category)
            } else {
                panel.model.collapsedCategories.insert(category)
            }
        }
        action(libraries, "filter") { panel, args in
            panel.model.filterText = args.first?.asString ?? ""
        }
        action(libraries, "deselect") { panel, _ in
            panel.model.clearSelection()
        }
        action(libraries, "dismiss") { panel, _ in
            panel.model.notice = nil
            panel.model.errorMessage = nil
        }
        action(libraries, "openAccessSettings") { _, _ in
            NSWorkspace.shared.open(MenuView.fullDiskAccessPane)
        }
        action(libraries, "openWindow") { _, _ in
            MainWindow.shared.show()
        }
        action(libraries, "quit") { _, _ in
            NSApplication.shared.terminate(nil)
        }
        libraries.implementAsync("sysdata.delete") { [weak self] _, call in
            MainActor.assumeIsolated {
                guard let self else { return call.fail(.string("closed")) }
                let batch = self.model.selectedItems
                Task {
                    guard await DeleteAuthentication.authorize(
                        isRequired: self.model.requiresAuthenticationToDelete
                            && !ScanModel.passwordGuardsWholeBatch(batch),
                        reason: L("Confirm the delete.")
                    ) else { return call.reply(.bool(false)) }
                    call.reply(.bool(true))
                    await self.model.reclaimSelected()
                }
            }
        }
    }

    private func action(_ libraries: LoomLibraries, _ name: String, _ body: @escaping @MainActor (LoomPanel, [Value]) -> Void) {
        libraries.implementAction("sysdata." + name) { [weak self] args, _ in
            MainActor.assumeIsolated {
                guard let self else { return }
                body(self, args)
            }
        }
    }

    private func republish() {
        guard publish != nil else { return }
        let snapshot = withObservationTracking { PanelSnapshot.make(model) } onChange: { [weak self] in
            Task { @MainActor in self?.republish() }
        }
        publish?(snapshot)
    }

    private func republishFilter() {
        guard publishFilter != nil else { return }
        let text = withObservationTracking { model.filterText } onChange: { [weak self] in
            Task { @MainActor in self?.republishFilter() }
        }
        publishFilter?(.string(text))
    }
}

enum PanelSnapshot {
    @MainActor
    static func make(_ model: ScanModel) -> Value {
        let selected = model.selectedItems
        let measured = model.measuredBytes
        let safe = model.bytes(.safe)
        let review = model.bytes(.review)
        let manual = model.bytes(.manual)
        let scale = Double(max(measured, 1))
        var rows: [Value] = []
        for group in model.categories {
            let open = !model.collapsedCategories.contains(group.category)
            rows.append(.record([
                "key": .string("c:" + group.category.rawValue),
                "id": .string(group.category.rawValue),
                "kind": .string("category"),
                "title": .string(group.category.title),
                "size": .string(group.items.allSatisfy { $0.sizeBytes == nil } ? "—" : group.total.byteString),
                "open": .bool(open),
                "checked": .bool(model.isCategorySelected(group.category)),
                "selectable": .bool(model.categoryHasSelectableItems(group.category)),
            ]))
            guard open else { continue }
            for item in group.items {
                rows.append(.record([
                    "key": .string("i:" + item.id),
                    "id": .string(item.id),
                    "kind": .string("item"),
                    "title": .string(item.name),
                    "detail": .string(item.detail),
                    "size": .string(item.sizeBytes?.byteString ?? "—"),
                    "safety": .string(item.safety == .safe ? "safe" : item.safety == .review ? "review" : "manual"),
                    "badge": .string(item.safety.label),
                    "idle": .string(item.idleLabel ?? ""),
                    "checked": .bool(model.selectedIDs.contains(item.id)),
                    "selectable": .bool(!item.action.isManual),
                    "busy": .bool(model.busyItemIDs.contains(item.id)),
                ]))
            }
        }
        let reviewCount = selected.filter { $0.safety == .review }.count
        let rootCount = selected.filter(\.action.needsAdministrator).count
        var warnings: [String] = []
        if reviewCount > 0 {
            let names = selected.filter { $0.safety == .review }.prefix(4).map(\.name).joined(separator: ", ")
            warnings.append(L("%lld marked Review go to the Trash: %@", reviewCount, names + (reviewCount > 4 ? ", …" : "")))
        }
        if rootCount > 1 {
            warnings.append(selected.contains { $0.action.asksForThePasswordSeparately }
                ? L("%lld items need root; the password may be asked more than once.", rootCount)
                : L("%lld items need root; the password is asked once.", rootCount))
        } else if rootCount == 1 {
            warnings.append(L("1 item needs root."))
        }
        return .record([
            "scanning": .bool(model.isScanning),
            "scanned": .bool(model.hasScanned),
            "access": .bool(model.hasFullDiskAccess),
            "progress": .double(model.probesTotal > 0 ? Double(model.probesFinished) / Double(model.probesTotal) : 0),
            "total": .string(measured.byteString),
            "hasItems": .bool(!model.visibleItems.isEmpty),
            "status": .string(model.isScanning && !model.phase.isEmpty ? model.phase
                : L("%@ safe to free now · %@ free on disk · %@ purgeable",
                    model.safeBytes.byteString, model.freeBytes.byteString, model.purgeableBytes.byteString)),
            "safe": .double(Double(safe) / scale),
            "review": .double(Double(review) / scale),
            "manual": .double(Double(manual) / scale),
            "safeText": .string(safe.byteString),
            "reviewText": .string(review.byteString),
            "manualText": .string(manual.byteString),
            "filtering": .bool(!model.filterText.isEmpty),
            "rows": .list(rows),
            "selectedCount": .int(selected.count),
            "selectedSize": .string(model.selectedBytes.byteString),
            "deleteTitle": .string(L("Delete %lld items", selected.count)),
            "confirmTitle": .string(L("Delete %lld items?", selected.count)),
            "confirmText": .string(([L("Frees about %@. ", model.selectedBytes.byteString)] + warnings).joined(separator: "\n")),
            "busy": .bool(!model.busyItemIDs.isEmpty),
            "notice": .string(model.errorMessage ?? model.notice ?? ""),
            "failed": .bool(model.errorMessage != nil),
            "reclaimed": .string(model.reclaimedBytes > 0 ? L("Reclaimed this session: %@", model.reclaimedBytes.byteString) : ""),
        ])
    }
}
