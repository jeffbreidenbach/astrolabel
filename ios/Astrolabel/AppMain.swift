import SwiftUI
import UniformTypeIdentifiers

@main
struct AstrolabelApp: App {
    @StateObject private var model = Model()
    @Environment(\.scenePhase) private var phase

    var body: some Scene {
        WindowGroup {
            RootView(model: model)
                .preferredColorScheme(.dark)
                .onChange(of: phase, initial: true) { _, p in
                    if p == .active { model.setActive(true) } else if p == .background { model.setActive(false) }
                }
        }
    }
}

enum Palette {
    static let green = UIColor(red: 80 / 255, green: 220 / 255, blue: 120 / 255, alpha: 1)
    static let amber = UIColor(red: 1, green: 196 / 255, blue: 70 / 255, alpha: 1)
    static let clear = Color(red: 0.6, green: 0.1, blue: 0.1)
}

/// The one screen: the camera, or the chart or a measured photo over it.
struct RootView: View {
    @ObservedObject var model: Model
    @State private var about = false
    @State private var saving: PayloadFile?

    private static let sampleCharts = URL(string: "https://github.com/jeffbreidenbach/astrolabel/releases/tag/sample-charts")!

    var body: some View {
        GeometryReader { geo in
            ZStack {
                Color.black
                switch model.screen {
                case .fix: CameraView(model: model)
                case .chart:
                    ChartView(model: model, insets: EdgeInsets(
                        top: geo.safeAreaInsets.top + 60, leading: 0, bottom: geo.safeAreaInsets.bottom, trailing: 0))
                case .photo: MeasureView(model: model)
                }
            }
            .ignoresSafeArea()
        }
        .overlay(alignment: .top) { topBar.padding(.horizontal, 12).padding(.top, 4) }
        .overlay(alignment: .bottom) { bottomBar.padding(.horizontal, 12).padding(.bottom, 4) }
        .overlay { ToastView(text: $model.toast) }
        .sheet(isPresented: $about) { AboutView() }
        .fileExporter(isPresented: Binding(get: { saving != nil }, set: { if !$0 { saving = nil } }),
                      document: saving, contentType: .data, defaultFilename: "payload.bin") { r in
            switch r {
            case .success: model.toast = "Saved"
            case .failure: model.toast = "Could not save"
            }
        }
    }

    private var topBar: some View {
        HStack(alignment: .top, spacing: 10) {
            if model.screen == .fix {
                if !model.chartEmpty {
                    Button { model.show(.chart) } label: {
                        ChartThumb(model: model)
                            .frame(width: 104, height: 104)
                            .background(Color(red: 6 / 255, green: 9 / 255, blue: 22 / 255).opacity(0.8))
                            .modifier(Tile())
                    }
                    .accessibilityLabel("Open chart")
                }
                if !model.chartEmpty || model.undoPending {
                    Button(model.undoPending ? "Undo" : "Clear") { model.clearOrUndo() }
                        .font(.subheadline.bold())
                        .padding(.horizontal, 14)
                        .padding(.vertical, 8)
                        .background(Palette.clear.opacity(0.92), in: Capsule())
                        .overlay(Capsule().strokeBorder(Color(red: 1, green: 0.43, blue: 0.39), lineWidth: 1.5))
                        .foregroundStyle(.white)
                }
                Spacer()
                Menu {
                    Toggle("Overlay", systemImage: "square.on.square", isOn: $model.overlay)
                    Link(destination: Self.sampleCharts) { Label("Sample charts", systemImage: "printer") }
                    Button("About", systemImage: "info.circle") { about = true }
                } label: {
                    Image(systemName: "ellipsis").font(.title3.bold()).foregroundStyle(.white)
                        .frame(width: 44, height: 44)
                        .background(.ultraThinMaterial, in: Circle())
                }
                .accessibilityLabel("Menu")
            } else {
                Button { model.show(.fix) } label: {
                    CameraTile(turn: model.viewTurn).frame(width: 104, height: 104).modifier(Tile())
                }
                .accessibilityLabel("Back to the camera")
                Spacer()
            }
        }
    }

    private var bottomBar: some View {
        VStack(spacing: 12) {
            if model.screen == .fix {
                if model.showPayload, let p = model.payload { PayloadChip(payload: p, model: model, saving: $saving) }
                Button { model.takePhoto() } label: { Shutter() }
                    .buttonStyle(.plain)
                    .opacity(model.measuring ? 0 : 1)
                    .disabled(model.measuring)
                    .accessibilityLabel("Take a photo to measure")
            }
            if model.screen == .photo { ColorKey(model: model) }
            if model.screen != .chart {
                HudView(state: model.hud).onLongPressGesture { model.captureFrames() }
            }
        }
    }
}

/// A corner tile's rounded edge.
private struct Tile: ViewModifier {
    func body(content: Content) -> some View {
        content.clipShape(RoundedRectangle(cornerRadius: 14))
            .overlay(RoundedRectangle(cornerRadius: 14).strokeBorder(.white.opacity(0.55), lineWidth: 1))
            .contentShape(Rectangle())
    }
}

/// The way back to the camera: the app's astrolabe, whose hand shows how far the view is turned.
private struct CameraTile: View {
    let turn: Double
    var body: some View {
        ZStack {
            Image("Plate").resizable()
            // The hand turns about its hub, a little below the art's center.
            Image("Hand").resizable().rotationEffect(.degrees(turn), anchor: UnitPoint(x: 0.5, y: 39.0 / 68))
        }
    }
}

/// The camera's shutter: a white ring around a white disc.
private struct Shutter: View {
    var body: some View {
        ZStack {
            Circle().strokeBorder(.black.opacity(0.4), lineWidth: 7)
            Circle().inset(by: 1.5).strokeBorder(.white, lineWidth: 4)
            Circle().inset(by: 8).fill(.white)
        }
        .frame(width: 68, height: 68)
        .contentShape(Circle())
    }
}

/// The readout: one slim pill, one line.
struct HudView: View {
    let state: HudState

    private var color: Color {
        switch state.kind {
        case .locked: Color(Palette.green)
        case .searching: Color(Palette.amber)
        default: Color(white: 0.67)
        }
    }

    var body: some View {
        HStack(spacing: 10) {
            if state.kind != .plain {
                HStack(spacing: 5) {
                    Circle().frame(width: 8, height: 8)
                    Text(state.title).font(.subheadline.bold())
                }
                .foregroundStyle(color)
            }
            if !state.body.isEmpty {
                Text(state.body).font(state.kind == .locked ? .body.bold() : .subheadline.bold())
                    .foregroundStyle(state.kind == .searching ? Color(white: 0.78) : .white)
            }
            if state.bars > 0 {
                HStack(spacing: 2) {
                    ForEach(0..<5, id: \.self) { i in
                        RoundedRectangle(cornerRadius: 1).fill(Color(Palette.green).opacity(i < state.bars ? 1 : 0.25)).frame(width: 5, height: 12)
                    }
                }
                .accessibilityElement()
                .accessibilityLabel("Confidence \(state.bars) of 5")
            }
            if !state.note.isEmpty { Text(state.note).font(.caption2).foregroundStyle(Color(white: 0.55)) }
        }
        .monospacedDigit()
        .lineLimit(1)
        .minimumScaleFactor(0.7)
        .padding(.horizontal, 16)
        .padding(.vertical, 10)
        .background(Color(red: 16 / 255, green: 18 / 255, blue: 20 / 255).opacity(0.82), in: Capsule())
    }
}

/// A payload, like a QR code's link in the Camera app: a link opens, text copies, bytes save.
private struct PayloadChip: View {
    let payload: Payload
    let model: Model
    @Binding var saving: PayloadFile?
    @Environment(\.openURL) private var openURL

    var body: some View {
        Button(action: act) {
            Label {
                // A link shows its host, and when too long loses its start,
                // never its end, where the registered domain is.
                Text(label).lineLimit(1).truncationMode(isLink ? .head : .tail)
            } icon: {
                Image(systemName: icon)
            }
            .font(.subheadline.weight(.semibold))
            .padding(.horizontal, 16)
            .padding(.vertical, 11)
            .background(Color(white: 0.98).opacity(0.93), in: Capsule())
            .foregroundStyle(Color(red: 26 / 255, green: 80 / 255, blue: 200 / 255))
        }
        .frame(maxWidth: 320)
    }

    private var isLink: Bool { if case .url = payload { true } else { false } }

    private var icon: String {
        switch payload {
        case .url: "link"
        case .text: "doc.on.doc"
        case .bytes: "square.and.arrow.down"
        }
    }

    private var label: String {
        switch payload {
        case .url(let u): Payload.webHost(u) ?? u
        case .text(let t): t.split(whereSeparator: \.isWhitespace).joined(separator: " ")
        case .bytes(let d): "\(d.count.formatted()) bytes"
        }
    }

    private func act() {
        switch payload {
        case .url(let u):
            // https only.
            if Payload.webHost(u) != nil, let url = URL(string: u) { openURL(url) } else { model.toast = u }
        case .text(let t):
            UIPasteboard.general.string = t
            model.toast = "Copied"
        case .bytes(let d):
            saving = PayloadFile(data: d)
        }
    }
}

/// Payload bytes to save; the name and type say nothing, as the bytes do not.
struct PayloadFile: FileDocument {
    static let readableContentTypes = [UTType.data]
    let data: Data
    init(data: Data) { self.data = data }
    init(configuration: ReadConfiguration) throws { data = configuration.file.regularFileContents ?? Data() }
    func fileWrapper(configuration: WriteConfiguration) throws -> FileWrapper { FileWrapper(regularFileWithContents: data) }
}

/// A short message that goes away by itself.
private struct ToastView: View {
    @Binding var text: String?
    var body: some View {
        if let t = text {
            Text(t).font(.subheadline.bold())
                .padding(.horizontal, 18).padding(.vertical, 12)
                .background(.regularMaterial, in: Capsule())
                .allowsHitTesting(false)
                .task(id: t) {
                    AccessibilityNotification.Announcement(t).post()
                    try? await Task.sleep(for: .seconds(1.8))
                    if !Task.isCancelled { text = nil }
                }
        }
    }
}

/// What the app is, its version, its website, and its privacy policy and open source notices.
struct AboutView: View {
    @Environment(\.dismiss) private var dismiss

    private var version: String { AppInfo.version + (Telemetry.enabled ? ", debug build" : "") }

    var body: some View {
        NavigationStack {
            List {
                Section {
                    LabeledContent("Version", value: version)
                } header: {
                    VStack(spacing: 10) {
                        ZStack { Image("Plate").resizable(); Image("Hand").resizable() }
                            .frame(width: 84, height: 84).clipShape(RoundedRectangle(cornerRadius: 19))
                        Text("Astrolabel").font(.title2.bold()).foregroundStyle(.primary)
                        Text("A self-locating halftone").font(.subheadline)
                    }
                    .textCase(nil)
                    .frame(maxWidth: .infinity)
                    .padding(.vertical, 12)
                }
                Section {
                    Link("Website", destination: URL(string: "https://github.com/jeffbreidenbach/astrolabel")!)
                    NavigationLink("Privacy") { TextPage(title: "Privacy", file: "privacy") }
                    NavigationLink("Open Source") { TextPage(title: "Open Source", file: "open_source") }
                }
            }
            .navigationTitle("About")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } } }
        }
    }
}

/// A text bundled in the app: it works offline, as the app always is.
private struct TextPage: View {
    let title: String
    let file: String
    var body: some View {
        ScrollView {
            Text(Bundle.main.url(forResource: file, withExtension: "txt").flatMap { try? String(contentsOf: $0, encoding: .utf8) } ?? "")
                .font(.footnote)
                .textSelection(.enabled)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding()
        }
        .navigationTitle(title)
        .navigationBarTitleDisplayMode(.inline)
    }
}
