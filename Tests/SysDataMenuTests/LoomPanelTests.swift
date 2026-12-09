import Foundation
import LoomCompiler
import LoomCore
import Testing
@testable import SysDataMenu

@Suite @MainActor struct LoomPanelTests {
    private struct Manifest: Decodable {
        struct Function: Decodable, Equatable {
            let name: String
            let parameters: [String]
            let kind: String
            let access: String
        }
        let name: String
        let functions: [Function]
    }

    private static func item(_ id: String, _ category: StorageCategory, safety: Safety = .safe, bytes: Int64 = 1_000) -> StorageItem {
        StorageItem(
            id: id, category: category, name: id, detail: "test", sizeBytes: bytes, safety: safety,
            action: safety == .manual ? .manual("by hand") : .command(executable: "/usr/bin/false", arguments: [])
        )
    }

    private static func rows(_ snapshot: Value) -> [LoomRecord] {
        guard case .record(let panel) = snapshot, case .list(let rows)? = panel["rows"] else { return [] }
        return rows.compactMap { if case .record(let row) = $0 { row } else { nil } }
    }

    private static func driver(_ panel: LoomPanel, _ handlers: String) throws -> LoomRuntime {
        let source = "import sysdata\nstate done = \"\"\n\(handlers)\nText(done)"
        let document = try LoomCompiler.compile(source, libraries: panel.libraries, trust: .app)
        let runtime = LoomRuntime(document: document, libraries: panel.libraries, trust: .app)
        runtime.activateSources()
        return runtime
    }

    private static func waitUntil(_ condition: () -> Bool) async {
        for _ in 0..<200 where !condition() {
            try? await Task.sleep(for: .milliseconds(10))
        }
    }

    @Test func manifestMatchesTheHostLibrary() throws {
        let url = URL(filePath: #filePath).deletingLastPathComponent()
            .appending(path: "../../Sources/SysDataMenu/Panel/Panel.libraries.json")
        let manifest = try JSONDecoder().decode(Manifest.self, from: Data(contentsOf: url))
        let kinds: [LoomFunction.Kind: String] = [.pure: "pure", .action: "action", .source: "source", .async: "async"]
        let declared = LoomPanel.library.functions.map {
            Manifest.Function(name: $0.name, parameters: $0.parameters, kind: kinds[$0.kind]!, access: $0.access.name)
        }
        #expect(manifest.name == LoomPanel.library.name)
        #expect(manifest.functions == declared)
    }

    @Test func snapshotListsCategoriesThenTheirItemsAndFoldsHideItems() {
        let model = ScanModel(scansAutomatically: false, items: [
            Self.item("big", .xcode, bytes: 5_000),
            Self.item("manual", .snapshots, safety: .manual),
            Self.item("review", .xcode, safety: .review, bytes: 2_000),
        ])
        model.selectedIDs = ["big"]
        let rows = Self.rows(PanelSnapshot.make(model))
        #expect(rows.map { $0["key"] } == ["c:xcode", "i:big", "i:review", "c:snapshots", "i:manual"].map(Value.string))
        #expect(rows[1]["checked"] == .bool(true) && rows[2]["checked"] == .bool(false))
        #expect(rows[2]["safety"] == .string("review"))
        #expect(rows[3]["selectable"] == .bool(false) && rows[4]["selectable"] == .bool(false))

        model.collapsedCategories = [.xcode]
        #expect(Self.rows(PanelSnapshot.make(model)).map { $0["key"] } == ["c:xcode", "c:snapshots", "i:manual"].map(Value.string))
    }

    @Test func thePanelSlotFollowsTheModel() async {
        let model = ScanModel(scansAutomatically: false, items: [Self.item("a", .xcode)])
        let panel = LoomPanel(model: model)
        func field(_ name: String) -> Value? {
            guard case .record(let record)? = panel.view.runtime.value(of: "panel") else { return nil }
            return record[name]
        }
        #expect(field("hasItems") == .bool(true))
        model.selectedIDs = ["a"]
        await Self.waitUntil { field("selectedCount") == .int(1) }
        #expect(field("selectedCount") == .int(1))
    }

    @Test func theFilterFieldFollowsAFilterSetInTheWindow() async {
        let model = ScanModel(scansAutomatically: false, items: [Self.item("a", .xcode)])
        let panel = LoomPanel(model: model)
        model.filterText = "xc"
        await Self.waitUntil { panel.view.runtime.value(of: "query") == .string("xc") }
        #expect(panel.view.runtime.value(of: "query") == .string("xc"))
        model.filterText = ""
        await Self.waitUntil { panel.view.runtime.value(of: "query") == .string("") }
        #expect(panel.view.runtime.value(of: "query") == .string(""))
    }

    @Test func libraryActionsChangeTheSelectionAndTheFolds() throws {
        let model = ScanModel(scansAutomatically: false, items: [Self.item("a", .xcode), Self.item("b", .xcode)])
        let panel = LoomPanel(model: model)
        let runtime = try Self.driver(panel, """
            on toggle(id) { sysdata.toggle(id) }
            on category(id) { sysdata.toggleCategory(id) }
            on fold(id) { sysdata.fold(id) }
            on clear() { sysdata.deselect() }
            """)
        #expect(runtime.handle("toggle", [.string("a")]))
        #expect(model.selectedIDs == ["a"])
        _ = runtime.handle("category", [.string("xcode")])
        #expect(model.selectedIDs == ["a", "b"])
        _ = runtime.handle("clear")
        #expect(model.selectedIDs.isEmpty)
        _ = runtime.handle("fold", [.string("xcode")])
        #expect(model.collapsedCategories == [.xcode])
    }

    @Test func deleteRunsTheSelectionThroughTheReclaimPath() async throws {
        let model = ScanModel(scansAutomatically: false, items: [Self.item("fails", .other)])
        model.selectedIDs = ["fails"]
        let panel = LoomPanel(model: model)
        let runtime = try Self.driver(panel, """
            on remove() {
                try {
                    let ok = await sysdata.delete()
                    done = ok ? "yes" : "no"
                } catch err {
                    done = "error"
                }
            }
            """)
        _ = runtime.handle("remove")
        await Self.waitUntil { model.errorMessage != nil }
        #expect(runtime.value(of: "done") == .string("yes"))
        #expect(model.selectedIDs.isEmpty)
        #expect(model.errorMessage?.contains("fails") == true)
    }
}
