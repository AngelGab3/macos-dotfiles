import AppKit
import Foundation

// MARK: - Constants & Helpers

let daemonBase = "http://127.0.0.1:8767"

struct SearchResult: Codable {
    let id: String?
    let title: String?
    let channel: String?
    let duration: Double?
    let url: String?
}

func colorFromHex(_ hex: String, alpha: CGFloat = 1.0) -> NSColor {
    let clean = hex.trimmingCharacters(in: CharacterSet.alphanumerics.inverted)
    guard clean.count == 6, let val = UInt64(clean, radix: 16) else {
        return NSColor(calibratedRed: 0.929, green: 0.933, blue: 0.949, alpha: alpha)
    }
    let r = CGFloat((val >> 16) & 0xFF) / 255.0
    let g = CGFloat((val >> 8) & 0xFF) / 255.0
    let b = CGFloat(val & 0xFF) / 255.0
    return NSColor(calibratedRed: r, green: g, blue: b, alpha: alpha)
}

func formatDuration(_ sec: Double?) -> String {
    guard let sRaw = sec, sRaw > 0 else { return "LIVE" }
    let s = Int(sRaw)
    let h = s / 3600
    let m = (s % 3600) / 60
    let r = s % 60
    if h > 0 {
        return String(format: "%d:%02d:%02d", h, m, r)
    }
    return String(format: "%d:%02d", m, r)
}

func postJSON(path: String, body: [String: Any], timeout: TimeInterval = 22.0, completion: @escaping ([String: Any]?) -> Void) {
    guard let url = URL(string: "\(daemonBase)\(path)") else {
        completion(nil)
        return
    }
    var req = URLRequest(url: url, timeoutInterval: timeout)
    req.httpMethod = "POST"
    req.setValue("application/json", forHTTPHeaderField: "Content-Type")
    req.httpBody = try? JSONSerialization.data(withJSONObject: body, options: [])

    URLSession.shared.dataTask(with: req) { data, _, _ in
        guard let data = data,
              let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else {
            completion(nil)
            return
        }
        completion(obj)
    }.resume()
}

func installEditMenu() {
    let mainMenu = NSMenu()
    let appItem = NSMenuItem()
    let appMenu = NSMenu()
    appMenu.addItem(withTitle: "Cerrar", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
    appItem.submenu = appMenu
    mainMenu.addItem(appItem)

    let editItem = NSMenuItem()
    let editMenu = NSMenu(title: "Edit")
    editMenu.addItem(withTitle: "Undo", action: Selector(("undo:")), keyEquivalent: "z")
    editMenu.addItem(withTitle: "Redo", action: Selector(("redo:")), keyEquivalent: "Z")
    editMenu.addItem(NSMenuItem.separator())
    editMenu.addItem(withTitle: "Cut", action: #selector(NSText.cut(_:)), keyEquivalent: "x")
    editMenu.addItem(withTitle: "Copy", action: #selector(NSText.copy(_:)), keyEquivalent: "c")
    editMenu.addItem(withTitle: "Paste", action: #selector(NSText.paste(_:)), keyEquivalent: "v")
    editMenu.addItem(withTitle: "Select All", action: #selector(NSText.selectAll(_:)), keyEquivalent: "a")
    editItem.submenu = editMenu
    mainMenu.addItem(editItem)

    NSApp.mainMenu = mainMenu
}

// MARK: - Keyable Borderless Panel

final class KeyablePanel: NSPanel {
    override var canBecomeKey: Bool { true }
    override var canBecomeMain: Bool { true }
}

final class SearchField: NSTextField {
    override func performKeyEquivalent(with event: NSEvent) -> Bool {
        if event.modifierFlags.contains(.command),
           let chars = event.charactersIgnoringModifiers?.lowercased() {
            switch chars {
            case "v": return NSApp.sendAction(#selector(NSText.paste(_:)), to: nil, from: self)
            case "c": return NSApp.sendAction(#selector(NSText.copy(_:)), to: nil, from: self)
            case "x": return NSApp.sendAction(#selector(NSText.cut(_:)), to: nil, from: self)
            case "a": return NSApp.sendAction(#selector(NSText.selectAll(_:)), to: nil, from: self)
            case "z": return NSApp.sendAction(Selector(("undo:")), to: nil, from: self)
            default: break
            }
        }
        return super.performKeyEquivalent(with: event)
    }
}

// MARK: - Result Row View (Spotlight Mode)

final class ResultRowView: NSView {
    let index: Int
    var onPlay: ((Int) -> Void)?
    var onAdd: ((Int) -> Void)?
    var added: Bool = false {
        didSet { updateAddButton() }
    }
    var selected: Bool = false {
        didSet { needsDisplay = true; updateBg() }
    }

    private let titleLabel = NSTextField(labelWithString: "")
    private let subLabel = NSTextField(labelWithString: "")
    private let durLabel = NSTextField(labelWithString: "")
    private let addButton = NSButton(title: "+", target: nil, action: nil)
    private let fgColor: NSColor

    init(index: Int, item: [String: Any], fgColor: NSColor) {
        self.index = index
        self.fgColor = fgColor
        super.init(frame: .zero)
        wantsLayer = true
        layer?.cornerRadius = 9

        let title = (item["title"] as? String) ?? "Sin título"
        let channel = (item["channel"] as? String) ?? "YouTube"
        let dur = item["duration"] as? Double

        titleLabel.stringValue = title
        titleLabel.font = NSFont.systemFont(ofSize: 12, weight: .medium)
        titleLabel.textColor = fgColor
        titleLabel.lineBreakMode = .byTruncatingTail

        subLabel.stringValue = channel
        subLabel.font = NSFont.systemFont(ofSize: 10.5, weight: .regular)
        subLabel.textColor = fgColor.withAlphaComponent(0.55)
        subLabel.lineBreakMode = .byTruncatingTail

        durLabel.stringValue = formatDuration(dur)
        durLabel.font = NSFont.monospacedDigitSystemFont(ofSize: 10.5, weight: .regular)
        durLabel.textColor = fgColor.withAlphaComponent(0.5)
        durLabel.alignment = .right

        addButton.isBordered = false
        addButton.wantsLayer = true
        addButton.layer?.cornerRadius = 6
        addButton.font = NSFont.systemFont(ofSize: 12, weight: .bold)
        addButton.target = self
        addButton.action = #selector(handleAdd)
        updateAddButton()

        addSubview(titleLabel)
        addSubview(subLabel)
        addSubview(durLabel)
        addSubview(addButton)

        let tracking = NSTrackingArea(
            rect: .zero,
            options: [.mouseEnteredAndExited, .activeAlways, .inVisibleRect],
            owner: self,
            userInfo: nil
        )
        addTrackingArea(tracking)
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }

    private func updateBg() {
        layer?.backgroundColor = selected
            ? fgColor.withAlphaComponent(0.09).cgColor
            : NSColor.clear.cgColor
    }

    private func updateAddButton() {
        if added {
            addButton.title = "✓"
            addButton.layer?.backgroundColor = NSColor(calibratedRed: 0.18, green: 0.49, blue: 0.36, alpha: 0.18).cgColor
            addButton.contentTintColor = NSColor(calibratedRed: 0.12, green: 0.39, blue: 0.27, alpha: 1.0)
        } else {
            addButton.title = "+"
            addButton.layer?.backgroundColor = fgColor.withAlphaComponent(0.08).cgColor
            addButton.contentTintColor = fgColor.withAlphaComponent(0.8)
        }
    }

    override func layout() {
        super.layout()
        let w = bounds.width
        addButton.frame = NSRect(x: w - 30, y: (bounds.height - 22) / 2, width: 22, height: 22)
        durLabel.frame = NSRect(x: w - 82, y: (bounds.height - 16) / 2, width: 46, height: 16)
        let textW = max(80, w - 98)
        titleLabel.frame = NSRect(x: 10, y: 20, width: textW, height: 18)
        subLabel.frame = NSRect(x: 10, y: 5, width: textW, height: 15)
    }

    override func mouseDown(with event: NSEvent) {
        let loc = convert(event.locationInWindow, from: nil)
        if addButton.frame.contains(loc) { return }
        onPlay?(index)
    }

    @objc private func handleAdd() {
        onAdd?(index)
    }
}

// MARK: - Inline Overlay Controller

final class InlineOverlayController: NSObject, NSWindowDelegate, NSTextFieldDelegate {
    private let panel: KeyablePanel
    private let textField = SearchField()
    private var submitted = false
    private let radioMode: Bool

    init(rect: NSRect, bgHex: String, fgHex: String, radioMode: Bool = false) {
        self.radioMode = radioMode
        let fg = colorFromHex(fgHex)
        let bg = colorFromHex(bgHex)

        panel = KeyablePanel(
            contentRect: rect,
            styleMask: [.borderless],
            backing: .buffered,
            defer: false
        )
        super.init()

        panel.delegate = self
        panel.level = .floating
        panel.isOpaque = false
        panel.backgroundColor = .clear
        panel.hasShadow = false
        panel.hidesOnDeactivate = false
        panel.appearance = NSAppearance(named: .aqua)
        panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]

        let vfx = NSVisualEffectView(frame: NSRect(origin: .zero, size: rect.size))
        vfx.material = .popover
        vfx.blendingMode = .behindWindow
        vfx.state = .active
        vfx.wantsLayer = true
        vfx.layer?.cornerRadius = 10
        vfx.layer?.masksToBounds = true
        vfx.layer?.borderWidth = 1.0
        vfx.layer?.borderColor = fg.withAlphaComponent(0.24).cgColor

        let tint = NSView(frame: vfx.bounds)
        tint.wantsLayer = true
        tint.layer?.backgroundColor = NSColor.white.withAlphaComponent(0.72).cgColor
        vfx.addSubview(tint)

        let iconView = NSImageView(frame: NSRect(x: 9, y: (rect.height - 14) / 2, width: 14, height: 14))
        if let sym = NSImage(systemSymbolName: "magnifyingglass", accessibilityDescription: "Buscar") {
            iconView.image = sym
            iconView.contentTintColor = fg.withAlphaComponent(0.68)
        }
        vfx.addSubview(iconView)

        textField.frame = NSRect(x: 27, y: (rect.height - 19) / 2, width: max(60, rect.width - 36), height: 19)
        textField.isBordered = false
        textField.drawsBackground = false
        textField.focusRingType = .none
        textField.font = NSFont.systemFont(ofSize: 11.5, weight: .regular)
        textField.textColor = fg
        textField.placeholderAttributedString = NSAttributedString(
            string: radioMode ? "Buscar estación de radio o género…" : "Buscar canción o link…",
            attributes: [
                .foregroundColor: fg.withAlphaComponent(0.45),
                .font: NSFont.systemFont(ofSize: 11.5, weight: .regular),
            ]
        )
        textField.delegate = self
        vfx.addSubview(textField)

        // Subtle matching background wash from Pywal
        tint.layer?.backgroundColor = bg.blended(withFraction: 0.72, of: .white)?
            .withAlphaComponent(0.86).cgColor ?? NSColor.white.withAlphaComponent(0.82).cgColor

        panel.contentView = vfx
    }

    func show() {
        NSApp.activate(ignoringOtherApps: true)
        panel.makeKeyAndOrderFront(nil)
        panel.makeFirstResponder(textField)
    }

    func windowDidResignKey(_ notification: Notification) {
        if !submitted {
            exit(0)
        }
    }

    func control(_ control: NSControl, textView: NSTextView, doCommandBy commandSelector: Selector) -> Bool {
        if commandSelector == #selector(NSResponder.cancelOperation(_:)) {
            panel.orderOut(nil)
            exit(0)
        }
        if commandSelector == #selector(NSResponder.insertNewline(_:)) {
            let q = textField.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
            submitted = true
            panel.orderOut(nil)
            if q.isEmpty {
                exit(0)
            }
            if radioMode {
                postJSON(path: "/api/radio/search", body: ["query": q], timeout: 12.0) { _ in
                    exit(0)
                }
            } else {
                postJSON(path: "/api/search", body: ["query": q], timeout: 24.0) { _ in
                    exit(0)
                }
            }
            return true
        }
        return false
    }
}

// MARK: - Spotlight Pill Controller (Alt+Y)

final class SpotlightController: NSObject, NSWindowDelegate, NSTextFieldDelegate {
    private let panel: KeyablePanel
    private let vfx: NSVisualEffectView
    private let tint: NSView
    private let iconView: NSImageView
    private let textField = SearchField()
    private let statusLabel = NSTextField(labelWithString: "")
    private let resultsContainer = NSView()

    private let bgColor: NSColor
    private let fgColor: NSColor
    private let pillWidth: CGFloat = 440
    private let baseHeight: CGFloat = 48
    private var anchorTopY: CGFloat = 0
    private var anchorX: CGFloat = 0

    private var results: [[String: Any]] = []
    private var rowViews: [ResultRowView] = []
    private var selectedIndex: Int = 0
    private var searching = false
    private var closing = false

    init(bgHex: String, fgHex: String) {
        self.bgColor = colorFromHex(bgHex)
        self.fgColor = colorFromHex(fgHex)

        let screen = NSScreen.main?.visibleFrame ?? NSRect(x: 0, y: 0, width: 1440, height: 900)
        self.anchorX = screen.midX - (440 / 2)
        self.anchorTopY = screen.maxY - min(180, screen.height * 0.18)

        let rect = NSRect(x: anchorX, y: anchorTopY - baseHeight, width: pillWidth, height: baseHeight)
        panel = KeyablePanel(
            contentRect: rect,
            styleMask: [.borderless],
            backing: .buffered,
            defer: false
        )
        vfx = NSVisualEffectView(frame: NSRect(origin: .zero, size: rect.size))
        tint = NSView(frame: vfx.bounds)
        iconView = NSImageView()
        super.init()

        panel.delegate = self
        panel.level = .floating
        panel.isOpaque = false
        panel.backgroundColor = .clear
        panel.hasShadow = true
        panel.appearance = NSAppearance(named: .aqua)
        panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]

        vfx.material = .popover
        vfx.blendingMode = .behindWindow
        vfx.state = .active
        vfx.wantsLayer = true
        vfx.layer?.cornerRadius = 14
        vfx.layer?.masksToBounds = true
        vfx.layer?.borderWidth = 1.0
        vfx.layer?.borderColor = fgColor.withAlphaComponent(0.16).cgColor

        tint.wantsLayer = true
        tint.layer?.backgroundColor = bgColor.blended(withFraction: 0.45, of: .white)?
            .withAlphaComponent(0.76).cgColor ?? NSColor.white.withAlphaComponent(0.74).cgColor
        vfx.addSubview(tint)

        if let sym = NSImage(systemSymbolName: "magnifyingglass", accessibilityDescription: "Buscar") {
            iconView.image = sym
            iconView.contentTintColor = fgColor.withAlphaComponent(0.68)
        }
        vfx.addSubview(iconView)

        textField.isBordered = false
        textField.drawsBackground = false
        textField.focusRingType = .none
        textField.font = NSFont.systemFont(ofSize: 15, weight: .regular)
        textField.textColor = fgColor
        textField.placeholderAttributedString = NSAttributedString(
            string: "Buscar canción, link o playlist de YouTube…",
            attributes: [
                .foregroundColor: fgColor.withAlphaComponent(0.42),
                .font: NSFont.systemFont(ofSize: 14.5, weight: .regular),
            ]
        )
        textField.delegate = self
        vfx.addSubview(textField)

        statusLabel.font = NSFont.systemFont(ofSize: 11, weight: .medium)
        statusLabel.textColor = fgColor.withAlphaComponent(0.55)
        statusLabel.alignment = .right
        statusLabel.stringValue = "↵ Buscar"
        vfx.addSubview(statusLabel)

        resultsContainer.wantsLayer = true
        vfx.addSubview(resultsContainer)

        panel.contentView = vfx
        layoutViews(height: baseHeight)
    }

    private func layoutViews(height: CGFloat) {
        let newFrame = NSRect(x: anchorX, y: anchorTopY - height, width: pillWidth, height: height)
        panel.setFrame(newFrame, display: true)
        vfx.frame = NSRect(origin: .zero, size: newFrame.size)
        tint.frame = vfx.bounds

        iconView.frame = NSRect(x: 16, y: height - 32, width: 17, height: 17)
        textField.frame = NSRect(x: 41, y: height - 35, width: pillWidth - 122, height: 22)
        statusLabel.frame = NSRect(x: pillWidth - 82, y: height - 32, width: 68, height: 17)

        let resH = max(0, height - baseHeight)
        resultsContainer.frame = NSRect(x: 8, y: 8, width: pillWidth - 16, height: max(0, resH - 8))
        let rowH: CGFloat = 44
        for (idx, rv) in rowViews.enumerated() {
            let y = resultsContainer.bounds.height - CGFloat(idx + 1) * rowH
            rv.frame = NSRect(x: 0, y: y, width: resultsContainer.bounds.width, height: rowH)
        }
    }

    func show() {
        NSApp.activate(ignoringOtherApps: true)
        panel.makeKeyAndOrderFront(nil)
        panel.makeFirstResponder(textField)
    }

    func windowDidResignKey(_ notification: Notification) {
        if !closing {
            exit(0)
        }
    }

    private func showResults(_ items: [[String: Any]]) {
        results = Array(items.prefix(3))
        rowViews.forEach { $0.removeFromSuperview() }
        rowViews.removeAll()
        selectedIndex = 0

        for (idx, item) in results.enumerated() {
            let rv = ResultRowView(index: idx, item: item, fgColor: fgColor)
            rv.selected = (idx == 0)
            rv.onPlay = { [weak self] i in self?.playIndex(i) }
            rv.onAdd = { [weak self] i in self?.addIndex(i) }
            resultsContainer.addSubview(rv)
            rowViews.append(rv)
        }

        if results.isEmpty {
            statusLabel.stringValue = "Sin resultados"
            layoutViews(height: baseHeight)
            return
        }

        statusLabel.stringValue = "↵ Reproducir"
        let expandedH = baseHeight + CGFloat(results.count) * 44 + 10
        layoutViews(height: expandedH)
    }

    private func updateSelection() {
        for (idx, rv) in rowViews.enumerated() {
            rv.selected = (idx == selectedIndex)
        }
    }

    private func playIndex(_ idx: Int) {
        guard idx >= 0 && idx < results.count else { return }
        let sel = results[idx]
        closing = true
        panel.orderOut(nil)
        let body: [String: Any] = [
            "id": sel["id"] ?? "",
            "url": sel["url"] ?? "",
            "title": sel["title"] ?? "",
            "channel": sel["channel"] ?? "",
            "duration": sel["duration"] ?? 0,
        ]
        postJSON(path: "/api/play", body: body, timeout: 10.0) { _ in
            exit(0)
        }
    }

    private func addIndex(_ idx: Int) {
        guard idx >= 0 && idx < results.count else { return }
        let sel = results[idx]
        let rv = rowViews[idx]
        rv.added = true
        let body: [String: Any] = [
            "id": sel["id"] ?? "",
            "url": sel["url"] ?? "",
            "title": sel["title"] ?? "",
            "channel": sel["channel"] ?? "",
            "duration": sel["duration"] ?? 0,
        ]
        postJSON(path: "/api/playlist/add", body: body, timeout: 8.0) { _ in }
    }

    func control(_ control: NSControl, textView: NSTextView, doCommandBy commandSelector: Selector) -> Bool {
        if commandSelector == #selector(NSResponder.cancelOperation(_:)) {
            closing = true
            panel.orderOut(nil)
            exit(0)
        }
        if commandSelector == #selector(NSResponder.moveDown(_:)) && !rowViews.isEmpty {
            selectedIndex = (selectedIndex + 1) % rowViews.count
            updateSelection()
            return true
        }
        if commandSelector == #selector(NSResponder.moveUp(_:)) && !rowViews.isEmpty {
            selectedIndex = (selectedIndex - 1 + rowViews.count) % rowViews.count
            updateSelection()
            return true
        }
        if commandSelector == #selector(NSResponder.insertNewline(_:)) {
            if !rowViews.isEmpty && !searching && textField.stringValue.trimmingCharacters(in: .whitespacesAndNewlines) == lastQuery {
                playIndex(selectedIndex)
                return true
            }
            let q = textField.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
            if q.isEmpty { return true }
            lastQuery = q
            searching = true
            statusLabel.stringValue = "Buscando…"
            postJSON(path: "/api/search", body: ["query": q], timeout: 24.0) { [weak self] payload in
                DispatchQueue.main.async {
                    guard let self = self else { return }
                    self.searching = false
                    let mode = (payload?["mode"] as? String) ?? ""
                    if mode == "play" || mode == "playlist" {
                        self.closing = true
                        self.panel.orderOut(nil)
                        exit(0)
                    }
                    if mode == "results", let items = payload?["results"] as? [[String: Any]] {
                        self.showResults(items)
                    } else {
                        self.statusLabel.stringValue = "Error"
                    }
                }
            }
            return true
        }
        return false
    }

    private var lastQuery = ""
}

// MARK: - Entrypoint

let args = Array(CommandLine.arguments.dropFirst())

if args.first == "--check" {
    print("{\"ok\":true}")
    exit(0)
}

let app = NSApplication.shared
app.setActivationPolicy(.accessory)
app.appearance = NSAppearance(named: .aqua)
installEditMenu()

if args.first == "--inline", args.count >= 5,
   let x = Double(args[1]),
   let y = Double(args[2]),
   let w = Double(args[3]),
   let h = Double(args[4]) {
    let bgHex = args.count >= 6 ? args[5] : "#edeef2"
    let fgHex = args.count >= 7 ? args[6] : "#282930"
    let radioMode = args.contains("--radio")
    let screenFrame = NSScreen.main?.frame ?? NSRect(x: 0, y: 0, width: 1440, height: 900)
    let appkitX = screenFrame.minX + CGFloat(x)
    let appkitY = screenFrame.maxY - CGFloat(y) - CGFloat(h)
    let rect = NSRect(x: appkitX, y: appkitY, width: CGFloat(w), height: CGFloat(h))
    let ctrl = InlineOverlayController(rect: rect, bgHex: bgHex, fgHex: fgHex, radioMode: radioMode)
    ctrl.show()
    app.run()
} else {
    let bgHex = args.count >= 2 ? args[1] : "#edeef2"
    let fgHex = args.count >= 3 ? args[2] : "#282930"
    let ctrl = SpotlightController(bgHex: bgHex, fgHex: fgHex)
    ctrl.show()
    app.run()
}
