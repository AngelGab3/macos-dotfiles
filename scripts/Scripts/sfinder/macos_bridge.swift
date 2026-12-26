import AppKit
import Foundation

// Small native macOS bridge for Sequoia Finder TUI:
//   macos_bridge airdrop <path...>
//   macos_bridge share <path...>
//   macos_bridge apps <path>
//   macos_bridge copy-files <path...>

private func fileURLs(from args: ArraySlice<String>) -> [URL] {
    let fm = FileManager.default
    var urls: [URL] = []
    for raw in args {
        let expanded = (raw as NSString).expandingTildeInPath
        if fm.fileExists(atPath: expanded) {
            urls.append(URL(fileURLWithPath: expanded))
        }
    }
    return urls
}

private final class ShareDelegate: NSObject, NSSharingServiceDelegate, NSSharingServicePickerDelegate, NSApplicationDelegate {
    private let mode: String
    private let urls: [URL]
    private var anchorWindow: NSWindow?
    private var activeService: NSSharingService?
    private var activePicker: NSSharingServicePicker?

    init(mode: String, urls: [URL]) {
        self.mode = mode
        self.urls = urls
        super.init()
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        // Safety timeout so background helper never hangs forever
        DispatchQueue.main.asyncAfter(deadline: .now() + 180) {
            NSApp.terminate(nil)
        }

        if mode == "airdrop" {
            guard let service = NSSharingService(named: .sendViaAirDrop) else {
                fputs("AirDrop service unavailable\n", stderr)
                NSApp.terminate(nil)
                return
            }
            service.delegate = self
            self.activeService = service
            NSApp.activate(ignoringOtherApps: true)
            DispatchQueue.main.async {
                service.perform(withItems: self.urls)
            }
        } else {
            let loc = NSEvent.mouseLocation
            let rect = NSRect(x: loc.x - 1, y: loc.y - 1, width: 2, height: 2)
            let win = NSWindow(
                contentRect: rect,
                styleMask: [.borderless],
                backing: .buffered,
                defer: false
            )
            win.backgroundColor = .clear
            win.isOpaque = false
            win.level = .floating
            win.collectionBehavior = [.canJoinAllSpaces, .transient]
            win.makeKeyAndOrderFront(nil)
            self.anchorWindow = win

            let picker = NSSharingServicePicker(items: urls)
            picker.delegate = self
            self.activePicker = picker

            NSApp.activate(ignoringOtherApps: true)
            DispatchQueue.main.async {
                if let cv = win.contentView {
                    picker.show(relativeTo: cv.bounds, of: cv, preferredEdge: .minY)
                } else {
                    NSApp.terminate(nil)
                }
            }
        }
    }

    func sharingService(_ sharingService: NSSharingService, didShareItems items: [Any]) {
        NSApp.terminate(nil)
    }

    func sharingService(_ sharingService: NSSharingService, didFailToShareItems items: [Any], error: Error) {
        fputs("\(error.localizedDescription)\n", stderr)
        NSApp.terminate(nil)
    }

    func sharingServicePicker(_ sharingServicePicker: NSSharingServicePicker, didChoose service: NSSharingService?) {
        guard let service = service else {
            NSApp.terminate(nil)
            return
        }
        service.delegate = self
        self.activeService = service
    }
}

private func runApps(path: String) {
    let expanded = (path as NSString).expandingTildeInPath
    let url = URL(fileURLWithPath: expanded)
    let ws = NSWorkspace.shared
    let defaultURL = ws.urlForApplication(toOpen: url)?.standardizedFileURL
    let allURLs = ws.urlsForApplications(toOpen: url)

    var seen = Set<String>()
    var entries: [[String: Any]] = []

    func add(_ appURL: URL, isDefault: Bool) {
        let std = appURL.standardizedFileURL
        let key = std.path
        if seen.contains(key) { return }
        seen.insert(key)
        let name = std.deletingPathExtension().lastPathComponent
        entries.append([
            "name": name,
            "path": key,
            "default": isDefault,
        ])
    }

    if let def = defaultURL {
        add(def, isDefault: true)
    }
    let others = allURLs.sorted {
        $0.deletingPathExtension().lastPathComponent.localizedCaseInsensitiveCompare(
            $1.deletingPathExtension().lastPathComponent
        ) == .orderedAscending
    }
    for u in others {
        add(u, isDefault: defaultURL?.path == u.standardizedFileURL.path)
    }

    if let data = try? JSONSerialization.data(withJSONObject: entries, options: []),
       let text = String(data: data, encoding: .utf8) {
        print(text)
    } else {
        print("[]")
    }
}

private func runCopyFiles(urls: [URL]) {
    let pb = NSPasteboard.general
    pb.clearContents()
    let nsurls = urls.map { $0 as NSURL }
    let ok = pb.writeObjects(nsurls)
    if !ok {
        fputs("Failed to write files to NSPasteboard\n", stderr)
        exit(1)
    }
}

let args = Array(CommandLine.arguments.dropFirst())
guard let cmd = args.first else {
    fputs("Usage: macos_bridge <airdrop|share|apps|copy-files> <path...>\n", stderr)
    exit(2)
}

switch cmd {
case "apps":
    guard args.count >= 2 else {
        print("[]")
        exit(0)
    }
    runApps(path: args[1])

case "copy-files":
    let urls = fileURLs(from: args.dropFirst())
    guard !urls.isEmpty else {
        fputs("No valid paths provided\n", stderr)
        exit(1)
    }
    runCopyFiles(urls: urls)

case "airdrop", "share":
    let urls = fileURLs(from: args.dropFirst())
    guard !urls.isEmpty else {
        fputs("No valid paths provided\n", stderr)
        exit(1)
    }
    let app = NSApplication.shared
    app.setActivationPolicy(.accessory)
    let delegate = ShareDelegate(mode: cmd, urls: urls)
    app.delegate = delegate
    withExtendedLifetime(delegate) {
        app.run()
    }

default:
    fputs("Unknown command: \(cmd)\n", stderr)
    exit(2)
}
