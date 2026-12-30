import AppKit
import Foundation

// MARK: - Helpers

func colorFromHex(_ hex: String, alpha: CGFloat = 1.0) -> NSColor {
    let clean = hex.trimmingCharacters(in: CharacterSet.alphanumerics.inverted)
    guard clean.count == 6, let val = UInt64(clean, radix: 16) else {
        return NSColor(calibratedRed: 0.08, green: 0.09, blue: 0.12, alpha: alpha)
    }
    let r = CGFloat((val >> 16) & 0xFF) / 255.0
    let g = CGFloat((val >> 8) & 0xFF) / 255.0
    let b = CGFloat(val & 0xFF) / 255.0
    return NSColor(calibratedRed: r, green: g, blue: b, alpha: alpha)
}

func isDark(_ c: NSColor) -> Bool {
    guard let rgb = c.usingColorSpace(.sRGB) else { return true }
    let lum = 0.2126 * rgb.redComponent + 0.7152 * rgb.greenComponent + 0.0722 * rgb.blueComponent
    return lum < 0.5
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
    editMenu.addItem(withTitle: "Cut", action: #selector(NSText.cut(_:)), keyEquivalent: "x")
    editMenu.addItem(withTitle: "Copy", action: #selector(NSText.copy(_:)), keyEquivalent: "c")
    editMenu.addItem(withTitle: "Paste", action: #selector(NSText.paste(_:)), keyEquivalent: "v")
    editMenu.addItem(withTitle: "Select All", action: #selector(NSText.selectAll(_:)), keyEquivalent: "a")
    editItem.submenu = editMenu
    mainMenu.addItem(editItem)
    NSApp.mainMenu = mainMenu
}

final class KeyablePanel: NSPanel {
    override var canBecomeKey: Bool { true }
    override var canBecomeMain: Bool { true }
}

final class InputField: NSTextField {
    var onTab: (() -> Void)?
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

enum NoteMode: Int, CaseIterable {
    case nota = 0
    case tarea = 1
    case formula = 2

    var label: String {
        switch self {
        case .nota: return "Nota"
        case .tarea: return "Tarea"
        case .formula: return "Fórmula"
        }
    }

    var placeholder: String {
        switch self {
        case .nota: return "Escribe una nota rápida para hoy…"
        case .tarea: return "Nueva tarea pendiente…"
        case .formula: return "\\int_0^1 x^2\\,dx = \\frac{1}{3}"
        }
    }
}

// MARK: - Daily Note Writer

func saveToDailyNote(text: String, mode: NoteMode, tag: String) {
    let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
    guard !trimmed.isEmpty else { return }

    let fm = FileManager.default
    let home = fm.homeDirectoryForCurrentUser
    let dir = home.appendingPathComponent("Notes/diario")
    try? fm.createDirectory(at: dir, withIntermediateDirectories: true)

    let dfDay = DateFormatter()
    dfDay.dateFormat = "yyyy-MM-dd"
    let day = dfDay.string(from: Date())

    let dfHM = DateFormatter()
    dfHM.dateFormat = "HH:mm"
    let hm = dfHM.string(from: Date())

    let fileURL = dir.appendingPathComponent("\(day).md")
    var content: String
    if let existing = try? String(contentsOf: fileURL, encoding: .utf8) {
        content = existing
    } else {
        content = "# \(day)\n\n## Tareas\n\n## Notas rápidas\n"
    }

    let tagPrefix = tag.isEmpty ? "" : "\(tag) "
    let entryLine: String
    let sectionHeader: String
    switch mode {
    case .tarea:
        entryLine = "- [ ] \(tagPrefix)\(trimmed)"
        sectionHeader = "## Tareas"
    case .formula:
        let wrapped = trimmed.hasPrefix("$") ? trimmed : "$\(trimmed)$"
        entryLine = "- \(hm) \(tagPrefix)\(wrapped)"
        sectionHeader = "## Notas rápidas"
    case .nota:
        entryLine = "- \(hm) \(tagPrefix)\(trimmed)"
        sectionHeader = "## Notas rápidas"
    }

    if let range = content.range(of: sectionHeader) {
        let afterHeader = range.upperBound
        if let nl = content[afterHeader...].firstIndex(of: "\n") {
            let insertAt = content.index(after: nl)
            content.insert(contentsOf: "\(entryLine)\n", at: insertAt)
        } else {
            content.append("\n\(entryLine)\n")
        }
    } else {
        if !content.hasSuffix("\n") { content.append("\n") }
        content.append("\n\(sectionHeader)\n\(entryLine)\n")
    }

    try? content.write(to: fileURL, atomically: true, encoding: .utf8)

    // Subtle sound & dock refresh
    let soundScript = home.appendingPathComponent("Scripts/widgets/sound_kit.sh").path
    if fm.isExecutableFile(atPath: soundScript) {
        let p = Process()
        p.executableURL = URL(fileURLWithPath: "/bin/bash")
        p.arguments = [soundScript, "note_saved"]
        try? p.run()
    }
    let osa = Process()
    osa.executableURL = URL(fileURLWithPath: "/usr/bin/osascript")
    osa.arguments = [
        "-e",
        "tell application id \"tracesOf.Uebersicht\" to repeat with wid in (id of every widget)\nif (wid as text) contains \"sequoia-dock\" then refresh widget id (wid as text)\nend repeat"
    ]
    try? osa.run()
}

// MARK: - App Delegate

final class QuickNoteDelegate: NSObject, NSApplicationDelegate, NSTextFieldDelegate {
    private var panel: KeyablePanel!
    private var field: InputField!
    private var modeButtons: [NSButton] = []
    private var tagButtons: [NSButton] = []
    private var currentMode: NoteMode = .nota
    private var currentTag: String = ""
    private let tags = ["", "⚡", "✦", "●", "◐", "○"]

    private let bgHex: String
    private let fgHex: String
    private let bgColor: NSColor
    private let fgColor: NSColor

    init(bgHex: String, fgHex: String) {
        self.bgHex = bgHex
        self.fgHex = fgHex
        self.bgColor = colorFromHex(bgHex, alpha: 0.94)
        self.fgColor = colorFromHex(fgHex, alpha: 1.0)
        super.init()
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        installEditMenu()

        let w: CGFloat = 520
        let h: CGFloat = 132
        let screen = NSScreen.main?.visibleFrame ?? NSRect(x: 0, y: 0, width: 1440, height: 900)
        let rect = NSRect(
            x: screen.midX - w / 2,
            y: screen.midY + screen.height * 0.14,
            width: w,
            height: h
        )

        panel = KeyablePanel(
            contentRect: rect,
            styleMask: [.borderless, .nonactivatingPanel],
            backing: .buffered,
            defer: false
        )
        panel.isOpaque = false
        panel.backgroundColor = .clear
        panel.level = .floating
        panel.hasShadow = true
        panel.collectionBehavior = [.canJoinAllSpaces, .transient, .fullScreenAuxiliary]

        let dark = isDark(bgColor)
        let content = NSView(frame: NSRect(x: 0, y: 0, width: w, height: h))
        content.wantsLayer = true
        content.layer?.cornerRadius = 18
        content.layer?.backgroundColor = (dark ? bgColor.withAlphaComponent(0.92) : NSColor(calibratedRed: 0.95, green: 0.955, blue: 0.97, alpha: 0.95)).cgColor
        content.layer?.borderWidth = 1.0
        content.layer?.borderColor = fgColor.withAlphaComponent(dark ? 0.22 : 0.16).cgColor
        panel.contentView = content

        let title = NSTextField(labelWithString: "Nota rápida · Diario de hoy")
        title.frame = NSRect(x: 18, y: h - 30, width: 220, height: 18)
        title.font = NSFont.systemFont(ofSize: 11.5, weight: .semibold)
        title.textColor = fgColor.withAlphaComponent(0.68)
        content.addSubview(title)

        // Mode segmented buttons
        var mx: CGFloat = w - 18 - (3 * 64 + 8)
        for mode in NoteMode.allCases {
            let btn = NSButton(title: mode.label, target: self, action: #selector(selectMode(_:)))
            btn.tag = mode.rawValue
            btn.isBordered = false
            btn.wantsLayer = true
            btn.layer?.cornerRadius = 8
            btn.font = NSFont.systemFont(ofSize: 11, weight: .medium)
            btn.frame = NSRect(x: mx, y: h - 33, width: 64, height: 22)
            content.addSubview(btn)
            modeButtons.append(btn)
            mx += 68
        }

        // Input field
        let fieldWrap = NSView(frame: NSRect(x: 16, y: 46, width: w - 32, height: 42))
        fieldWrap.wantsLayer = true
        fieldWrap.layer?.cornerRadius = 11
        fieldWrap.layer?.backgroundColor = fgColor.withAlphaComponent(0.06).cgColor
        fieldWrap.layer?.borderWidth = 1
        fieldWrap.layer?.borderColor = fgColor.withAlphaComponent(0.12).cgColor
        content.addSubview(fieldWrap)

        field = InputField(frame: NSRect(x: 12, y: 9, width: w - 56, height: 24))
        field.isBordered = false
        field.drawsBackground = false
        field.focusRingType = .none
        field.font = NSFont.systemFont(ofSize: 14, weight: .regular)
        field.textColor = fgColor
        field.delegate = self
        fieldWrap.addSubview(field)

        // Tag row + hint
        let tagLabel = NSTextField(labelWithString: "Marca:")
        tagLabel.frame = NSRect(x: 18, y: 15, width: 42, height: 16)
        tagLabel.font = NSFont.systemFont(ofSize: 10.5, weight: .regular)
        tagLabel.textColor = fgColor.withAlphaComponent(0.45)
        content.addSubview(tagLabel)

        var tx: CGFloat = 60
        for (idx, t) in tags.enumerated() {
            let lbl = t.isEmpty ? "—" : t
            let b = NSButton(title: lbl, target: self, action: #selector(selectTag(_:)))
            b.tag = idx
            b.isBordered = false
            b.wantsLayer = true
            b.layer?.cornerRadius = 6
            b.font = NSFont.systemFont(ofSize: 11, weight: .medium)
            b.frame = NSRect(x: tx, y: 12, width: 26, height: 22)
            content.addSubview(b)
            tagButtons.append(b)
            tx += 29
        }

        let hint = NSTextField(labelWithString: "Tab: tipo · Enter: guardar · Esc: salir")
        hint.alignment = .right
        hint.frame = NSRect(x: w - 240, y: 15, width: 222, height: 16)
        hint.font = NSFont.systemFont(ofSize: 10.5, weight: .regular)
        hint.textColor = fgColor.withAlphaComponent(0.42)
        content.addSubview(hint)

        updateButtons()

        NSApp.activate(ignoringOtherApps: true)
        panel.makeKeyAndOrderFront(nil)
        panel.makeFirstResponder(field)

        NotificationCenter.default.addObserver(
            forName: NSWindow.didResignKeyNotification,
            object: panel,
            queue: .main
        ) { _ in
            NSApp.terminate(nil)
        }
    }

    private func updateButtons() {
        for btn in modeButtons {
            let active = btn.tag == currentMode.rawValue
            btn.layer?.backgroundColor = active ? fgColor.cgColor : NSColor.clear.cgColor
            btn.contentTintColor = active ? bgColor : fgColor.withAlphaComponent(0.72)
            let attrs: [NSAttributedString.Key: Any] = [
                .foregroundColor: active ? bgColor : fgColor.withAlphaComponent(0.72),
                .font: NSFont.systemFont(ofSize: 11, weight: active ? .semibold : .medium),
            ]
            btn.attributedTitle = NSAttributedString(string: NoteMode(rawValue: btn.tag)?.label ?? "", attributes: attrs)
        }
        for btn in tagButtons {
            let active = tags[btn.tag] == currentTag
            btn.layer?.backgroundColor = active ? fgColor.withAlphaComponent(0.16).cgColor : NSColor.clear.cgColor
            let lbl = tags[btn.tag].isEmpty ? "—" : tags[btn.tag]
            let attrs: [NSAttributedString.Key: Any] = [
                .foregroundColor: fgColor.withAlphaComponent(active ? 1.0 : 0.55),
                .font: NSFont.systemFont(ofSize: 11, weight: .medium),
            ]
            btn.attributedTitle = NSAttributedString(string: lbl, attributes: attrs)
        }
        field.placeholderString = currentMode.placeholder
        field.font = currentMode == .formula
            ? NSFont.monospacedSystemFont(ofSize: 13, weight: .regular)
            : NSFont.systemFont(ofSize: 14, weight: .regular)
    }

    @objc private func selectMode(_ sender: NSButton) {
        if let m = NoteMode(rawValue: sender.tag) {
            currentMode = m
            updateButtons()
            panel.makeFirstResponder(field)
        }
    }

    @objc private func selectTag(_ sender: NSButton) {
        if sender.tag >= 0 && sender.tag < tags.count {
            currentTag = tags[sender.tag]
            updateButtons()
            panel.makeFirstResponder(field)
        }
    }

    func control(_ control: NSControl, textView: NSTextView, doCommandBy commandSelector: Selector) -> Bool {
        if commandSelector == #selector(NSResponder.insertNewline(_:)) {
            saveToDailyNote(text: field.stringValue, mode: currentMode, tag: currentTag)
            NSApp.terminate(nil)
            return true
        }
        if commandSelector == #selector(NSResponder.cancelOperation(_:)) {
            NSApp.terminate(nil)
            return true
        }
        if commandSelector == #selector(NSResponder.insertTab(_:)) {
            let next = (currentMode.rawValue + 1) % NoteMode.allCases.count
            currentMode = NoteMode(rawValue: next) ?? .nota
            updateButtons()
            return true
        }
        return false
    }
}

let args = CommandLine.arguments
let bgHex = args.count > 1 ? args[1] : "#0e0f14"
let fgHex = args.count > 2 ? args[2] : "#f4f5f8"

let app = NSApplication.shared
app.setActivationPolicy(.accessory)
let delegate = QuickNoteDelegate(bgHex: bgHex, fgHex: fgHex)
app.delegate = delegate
app.run()
