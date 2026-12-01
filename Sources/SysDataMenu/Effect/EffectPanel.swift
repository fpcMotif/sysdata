import AppKit
import EffectSwiftUI
import SwiftUI

struct EffectPanel: View {
    let model: ScanModel
    @State private var registrations: [NativeViewRegistration]?

    private static let script = Result {
        guard let url = Bundle.resources.url(forResource: "panel", withExtension: "js") else {
            throw CocoaError(.fileNoSuchFile)
        }
        return try String(contentsOf: url, encoding: .utf8)
    }

    var body: some View {
        Group {
            switch Self.script {
            case .success(let source):
                if let registrations {
                    EffectSwiftUISurface(script: source, registrations: registrations)
                }
            case .failure(let error):
                Text(verbatim: "Cannot load panel.js: \(error.localizedDescription)")
            }
        }
        .frame(width: 460, height: 640)
        .onAppear {
            if registrations == nil { registrations = PanelRegistrations.make(model: model) }
        }
    }
}

struct PanelItem: Encodable, Equatable {
    let id: String
    let name: String
    let category: String
    let categoryTitle: String
    let safety: String
    let size: Int64?
    let manual: Bool
    let busy: Bool
}

struct PanelSnapshot: Encodable, Equatable {
    let scanning: Bool
    let hasScanned: Bool
    let phase: String
    let probesFinished: Int
    let probesTotal: Int
    let fullDiskAccess: Bool
    let measured: Int64
    let free: Int64
    let capacity: Int64
    let hiddenCount: Int
    let notice: String?
    let error: String?
    let items: [PanelItem]

    @MainActor
    init(_ model: ScanModel) {
        scanning = model.isScanning
        hasScanned = model.hasScanned
        phase = model.phase
        probesFinished = model.probesFinished
        probesTotal = model.probesTotal
        fullDiskAccess = model.hasFullDiskAccess
        measured = model.measuredBytes
        free = model.freeBytes
        capacity = model.capacityBytes
        hiddenCount = model.hiddenCount
        notice = model.notice
        error = model.errorMessage
        let busy = model.busyItemIDs
        items = model.visibleItems.map { item in
            PanelItem(
                id: item.id, name: item.name, category: item.category.rawValue,
                categoryTitle: item.category.title, safety: item.safety.wireName,
                size: item.sizeBytes, manual: item.action.isManual, busy: busy.contains(item.id)
            )
        }
    }

    func encode(to encoder: Encoder) throws {
        var container = encoder.container(keyedBy: Keys.self)
        try container.encode(scanning, forKey: .scanning)
        try container.encode(hasScanned, forKey: .hasScanned)
        try container.encode(phase, forKey: .phase)
        try container.encode(probesFinished, forKey: .probesFinished)
        try container.encode(probesTotal, forKey: .probesTotal)
        try container.encode(fullDiskAccess, forKey: .fullDiskAccess)
        try container.encode(measured, forKey: .measured)
        try container.encode(free, forKey: .free)
        try container.encode(capacity, forKey: .capacity)
        try container.encode(hiddenCount, forKey: .hiddenCount)
        try container.encode(notice, forKey: .notice)
        try container.encode(error, forKey: .error)
        try container.encode(items, forKey: .items)
    }

    private enum Keys: String, CodingKey {
        case scanning, hasScanned, phase, probesFinished, probesTotal, fullDiskAccess
        case measured, free, capacity, hiddenCount, notice, error, items
    }
}

extension PanelItem {
    func encode(to encoder: Encoder) throws {
        var container = encoder.container(keyedBy: Keys.self)
        try container.encode(id, forKey: .id)
        try container.encode(name, forKey: .name)
        try container.encode(category, forKey: .category)
        try container.encode(categoryTitle, forKey: .categoryTitle)
        try container.encode(safety, forKey: .safety)
        try container.encode(size, forKey: .size)
        try container.encode(manual, forKey: .manual)
        try container.encode(busy, forKey: .busy)
    }

    private enum Keys: String, CodingKey {
        case id, name, category, categoryTitle, safety, size, manual, busy
    }
}

extension Safety {
    var wireName: String {
        switch self {
        case .safe: "safe"
        case .review: "review"
        case .manual: "manual"
        }
    }
}

struct HostCommand: Decodable, Equatable {
    let seq: Int
    let kind: String
    let ids: [String]
}

struct HostProps: Decodable {
    let commands: [HostCommand]
    let phrases: [String]
}

struct HostEvent: Encodable {
    var ack: Int?
    var snapshot: PanelSnapshot?
    var phrases: [String: String]?
}

struct ItemProps: Decodable {
    let id: String
    let selected: Bool
}

struct ItemEvent: Encodable {
    let action: String
    var selected: Bool?
}

struct OverviewProps: Decodable {
    let allSafeSelected: Bool
}

struct OverviewEvent: Encodable {
    let action: String
    var ids: [String]?
}

struct AtlasProps: Decodable {
    let category: String
    let scale: Int64
    let ids: [String]
}

struct ConfirmProps: Decodable {
    let ids: [String]
    let title: String
    let confirmTitle: String
}

struct ActionEvent: Encodable {
    let action: String
}

struct FilterProps: Decodable {
    let placeholder: String
}

struct FilterEvent: Encodable {
    let text: String
}

struct CategoryProps: Decodable {
    let category: String
}

struct ScrollProps: Decodable {
    let empty: Bool
}

enum PanelRegistrations {
    @MainActor
    static func make(model: ScanModel) -> [NativeViewRegistration] {
        [
            NativeViewRegistration(name: "SysDataHost") { (props: HostProps, emit: @escaping (HostEvent) -> Void, children: [AnyView]) in
                PanelHost(model: model, props: props, emit: emit, children: children)
            },
            NativeViewRegistration(name: "SysDataScroll") { (_: ScrollProps, _: @escaping (ActionEvent) -> Void, children: [AnyView]) in
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 8) {
                        ForEach(Array(children.enumerated()), id: \.offset) { $0.element }
                    }
                    .padding(.vertical, 4)
                }
                .modifier(ClearHoverOnScroll())
            },
            NativeViewRegistration(name: "SysDataCard") { (_: CategoryProps, _: @escaping (ActionEvent) -> Void, children: [AnyView]) in
                VStack(alignment: .leading, spacing: 4) {
                    ForEach(Array(children.enumerated()), id: \.offset) { $0.element }
                }
                .padding(10)
                .listCard()
            },
            NativeViewRegistration(name: "SysDataFilter") { (props: FilterProps, emit: @escaping (FilterEvent) -> Void) in
                PanelFilter(placeholder: props.placeholder, emit: emit)
            },
            NativeViewRegistration(name: "SysDataOverview") { (props: OverviewProps, emit: @escaping (OverviewEvent) -> Void) in
                PanelOverview(model: model, allSafeSelected: props.allSafeSelected, emit: emit)
            },
            NativeViewRegistration(name: "SysDataAtlas") { (props: AtlasProps, _: @escaping (ActionEvent) -> Void) in
                PanelAtlas(model: model, props: props)
            },
            NativeViewRegistration(name: "SysDataItem") { (props: ItemProps, emit: @escaping (ItemEvent) -> Void) in
                PanelItemRow(model: model, props: props, emit: emit)
            },
            NativeViewRegistration(name: "SysDataConfirm") { (props: ConfirmProps, emit: @escaping (ActionEvent) -> Void) in
                PanelConfirm(model: model, props: props, emit: emit)
            },
        ]
    }
}

struct PanelHost: View {
    let model: ScanModel
    let props: HostProps
    let emit: (HostEvent) -> Void
    let children: [AnyView]
    @State private var lastRun = 0

    var body: some View {
        let snapshot = PanelSnapshot(model)
        VStack(alignment: .leading, spacing: 8) {
            ForEach(Array(children.enumerated()), id: \.offset) { $0.element }
        }
        .padding(12)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .onAppear {
            emit(HostEvent(phrases: Dictionary(uniqueKeysWithValues: props.phrases.map { ($0, Self.localized($0)) })))
            emit(HostEvent(snapshot: snapshot))
        }
        .onChange(of: snapshot) { _, latest in emit(HostEvent(snapshot: latest)) }
        .onChange(of: props.commands, initial: true) { _, commands in run(commands) }
        .task {
            if !model.hasScanned, !model.isScanning { await model.scan() }
        }
    }

    private static func localized(_ key: String) -> String {
        Bundle.resources.localizedString(forKey: key, value: key, table: nil)
    }

    private func run(_ commands: [HostCommand]) {
        let pending = commands.filter { $0.seq > lastRun }
        guard let last = pending.last else { return }
        lastRun = last.seq
        for command in pending { perform(command) }
        emit(HostEvent(ack: last.seq))
    }

    private func perform(_ command: HostCommand) {
        let chosen = model.items.filter { command.ids.contains($0.id) }
        switch command.kind {
        case "scan":
            Task { await model.scan() }
        case "reclaim":
            Task {
                guard await DeleteAuthentication.authorize(
                    isRequired: model.requiresAuthenticationToDelete && !ScanModel.passwordGuardsWholeBatch(chosen),
                    reason: L("Confirm the delete.")
                ) else { return }
                await model.reclaim(chosen)
            }
        case "hide":
            chosen.forEach(model.hide)
        case "shrink":
            for item in chosen { Task { await model.shrink(item) } }
        case "unhideAll":
            model.unhideAll()
        case "openWindow":
            MainWindow.shared.show()
        case "quit":
            NSApp.terminate(nil)
        default:
            NSLog("SysData: unknown panel command %@", command.kind)
        }
    }
}

struct PanelFilter: View {
    let placeholder: String
    let emit: (FilterEvent) -> Void
    @State private var text = ""

    var body: some View {
        TextField(placeholder, text: $text)
            .textFieldStyle(.roundedBorder)
            .onChange(of: text) { _, latest in emit(FilterEvent(text: latest)) }
    }
}

struct PanelOverview: View {
    let model: ScanModel
    let allSafeSelected: Bool
    let emit: (OverviewEvent) -> Void

    var body: some View {
        DiskOverview(
            safe: model.bytes(.safe),
            review: model.bytes(.review),
            manual: model.bytes(.manual),
            free: model.freeBytes,
            capacity: model.capacityBytes,
            purgeable: model.purgeableBytes,
            pulse: pulse,
            showsGrowthArrow: (model.weeklyChange ?? 0) >= WeeklyDigest.floor,
            allSafeSelected: allSafeSelected,
            canSelectSafe: !model.isScanning && model.safeBytes > 0,
            onSelectSafe: { emit(OverviewEvent(action: "selectSafe")) },
            onPlan: { target in
                let plan = SpacePlan.build(
                    freeing: target,
                    from: model.visibleItems.filter { !model.busyItemIDs.contains($0.id) }
                )
                emit(OverviewEvent(action: "plan", ids: plan.items.map(\.id)))
            },
            canPlan: !model.isScanning,
            trend: model.keepsHistory ? model.history.scans.suffix(30).map(\.totalBytes) : []
        )
    }

    private var pulse: String {
        let size = model.measuredBytes.byteString
        let free = model.freeBytes.byteString
        guard let change = model.weeklyChange else { return L("%@ System Data · %@ free", size, free) }
        let signed = change < 0 ? "−" + abs(change).byteString : "+" + change.byteString
        return L("%@ System Data · %@ free · %@ this week", size, free, signed)
    }
}

struct PanelAtlas: View {
    let model: ScanModel
    let props: AtlasProps

    var body: some View {
        let ids = Set(props.ids)
        let members = model.items.filter { ids.contains($0.id) }
        func bytes(_ safety: Safety) -> Int64 {
            members.filter { $0.safety == safety }.reduce(0) { $0 + ($1.sizeBytes ?? 0) }
        }
        return AtlasBar(safe: bytes(.safe), review: bytes(.review), manual: bytes(.manual), scale: props.scale)
            .padding(.leading, 28)
    }
}

struct PanelItemRow: View {
    let model: ScanModel
    let props: ItemProps
    let emit: (ItemEvent) -> Void

    var body: some View {
        if let item = model.items.first(where: { $0.id == props.id }) {
            ItemRow(
                item: item,
                canExpand: model.canExpand(item),
                compactBadge: true,
                change: model.change(since: item),
                trend: model.series(for: item),
                isBusy: model.busyItemIDs.contains(item.id),
                isSelected: props.selected,
                onToggle: { emit(ItemEvent(action: "toggle", selected: $0)) },
                onDelete: { emit(ItemEvent(action: "delete")) },
                onHide: { emit(ItemEvent(action: "hide")) },
                onShrink: model.canShrink(item) ? { emit(ItemEvent(action: "shrink")) } : nil
            )
            .padding(.vertical, 4)
        }
    }
}

struct PanelConfirm: View {
    let model: ScanModel
    let props: ConfirmProps
    let emit: (ActionEvent) -> Void
    @State private var showsPlan = false
    @State private var copiedPlan = false

    var body: some View {
        let ids = Set(props.ids)
        let items = model.items.filter { ids.contains($0.id) }
        let plan = items.flatMap(\.action.plan)
        DeleteConfirmation(
            title: props.title,
            items: items,
            message: nil,
            confirmTitle: props.confirmTitle,
            needsAdministrator: items.contains { $0.action.needsAdministrator },
            offersDestination: items.contains { $0.safety == .review && !$0.action.isManual },
            deletesImmediately: Binding(
                get: { model.deletesReviewItemsImmediately },
                set: { model.deletesReviewItemsImmediately = $0 }
            ),
            showsPlan: $showsPlan,
            plan: plan,
            copiedPlan: copiedPlan,
            isAuthenticating: false,
            onCopyPlan: {
                NSPasteboard.general.clearContents()
                NSPasteboard.general.setString(plan.joined(separator: "\n"), forType: .string)
                copiedPlan = true
            },
            onCancel: { emit(ActionEvent(action: "cancel")) },
            onConfirm: { emit(ActionEvent(action: "confirm")) }
        )
    }
}
