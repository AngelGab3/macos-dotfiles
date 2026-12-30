import AppKit
import ApplicationServices
import AVFoundation
import Foundation
import Speech
import UserNotifications

// MARK: - Constants & Distributed IPC

let kAdaBundleID = "com.sequoia.ada-overlay"
let kAdaCommandNotification = Notification.Name("com.sequoia.ada.command")
let kWakePrefKey = "ada.wakeWordEnabled"
let kTTSPrefKey = "ada.ttsEnabled"
let kVoicePrefKey = "ada.voiceId"
let kSpeedPrefKey = "ada.speechRate"
let kContinuousConvKey = "ada.continuousConversation"
let kDefaultVoiceID = "edge:es-MX-DaliaNeural"
let kDefaultSpeechRate: Double = 1.20

struct AdaVoiceOption {
    let id: String
    let label: String
}

let kAdaVoiceOptions: [AdaVoiceOption] = [
    AdaVoiceOption(id: "edge:es-MX-DaliaNeural", label: "Dalia (MX · Neural)"),
    AdaVoiceOption(id: "edge:es-US-PalomaNeural", label: "Paloma (LatAm · Neural)"),
    AdaVoiceOption(id: "edge:es-CO-SalomeNeural", label: "Salomé (CO · Neural)"),
    AdaVoiceOption(id: "edge:es-AR-ElenaNeural", label: "Elena (AR · Neural)"),
    AdaVoiceOption(id: "edge:es-ES-ElviraNeural", label: "Elvira (ES · Neural)"),
    AdaVoiceOption(id: "edge:es-ES-XimenaNeural", label: "Ximena (ES · Neural)"),
    AdaVoiceOption(id: "apple:com.apple.ttsbundle.gryphon-neural_Carmen_es-MX_premium", label: "Carmen (Apple Local)")
]

// MARK: - Lightweight Stderr Logger

private let kAdaLogFormatter: ISO8601DateFormatter = {
    let f = ISO8601DateFormatter()
    f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
    return f
}()

func adaLog(_ message: String) {
    let ts = kAdaLogFormatter.string(from: Date())
    let line = "[\(ts)] \(message)\n"
    if let data = line.data(using: .utf8) {
        FileHandle.standardError.write(data)
    }
}

// MARK: - Theme (Sequoia Obsidian Liquid Glass + optional Pywal16 override)

struct AdaTheme {
    let bg: NSColor
    let fg: NSColor
    let accent: NSColor
    let liveDot: NSColor
    let warnAccent: NSColor
    let muted: NSColor
    let border: NSColor
    let isDark: Bool

    static func colorFromHex(_ hex: String, fallback: NSColor) -> NSColor {
        let clean = hex.trimmingCharacters(in: CharacterSet.alphanumerics.inverted)
        guard clean.count == 6, let val = UInt64(clean, radix: 16) else { return fallback }
        let r = CGFloat((val >> 16) & 0xFF) / 255.0
        let g = CGFloat((val >> 8) & 0xFF) / 255.0
        let b = CGFloat(val & 0xFF) / 255.0
        return NSColor(calibratedRed: r, green: g, blue: b, alpha: 1.0)
    }

    private static func configuredThemeMode() -> String {
        let cfgPath = (NSHomeDirectory() as NSString).appendingPathComponent(".config/sequoia-ada/config.json")
        guard let data = try? Data(contentsOf: URL(fileURLWithPath: cfgPath)),
              let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let mode = (obj["theme"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
              !mode.isEmpty else {
            return "dark"
        }
        return mode
    }

    static func load() -> AdaTheme {
        let liveDot = colorFromHex("#34d399", fallback: NSColor(calibratedRed: 0.204, green: 0.827, blue: 0.600, alpha: 1.0))
        let warnAccent = colorFromHex("#f59e0b", fallback: NSColor(calibratedRed: 0.961, green: 0.620, blue: 0.043, alpha: 1.0))
        let mode = configuredThemeMode()

        if mode == "wal" || mode == "light" {
            let defaultBg = NSColor(calibratedRed: 0.929, green: 0.933, blue: 0.949, alpha: 1.0)
            let defaultFg = NSColor(calibratedRed: 0.157, green: 0.161, blue: 0.188, alpha: 1.0)
            let defaultAccent = NSColor(calibratedRed: 0.322, green: 0.337, blue: 0.400, alpha: 1.0)
            let defaultMuted = NSColor(calibratedRed: 0.373, green: 0.388, blue: 0.439, alpha: 1.0)

            let walPath = (NSHomeDirectory() as NSString).appendingPathComponent(".cache/wal/colors-ubersicht.json")
            if mode == "wal",
               let data = try? Data(contentsOf: URL(fileURLWithPath: walPath)),
               let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any] {
                let bg = colorFromHex((obj["background"] as? String) ?? "#edeef2", fallback: defaultBg)
                let fg = colorFromHex((obj["foreground"] as? String) ?? "#282930", fallback: defaultFg)
                let accent = colorFromHex((obj["color1"] as? String) ?? "#525666", fallback: defaultAccent)
                let muted = colorFromHex((obj["color4"] as? String) ?? "#5f6370", fallback: defaultMuted)
                let rgb = bg.usingColorSpace(.sRGB) ?? bg
                let lum = 0.2126 * rgb.redComponent + 0.7152 * rgb.greenComponent + 0.0722 * rgb.blueComponent
                let isDark = lum < 0.45
                return AdaTheme(
                    bg: bg,
                    fg: fg,
                    accent: accent,
                    liveDot: liveDot,
                    warnAccent: warnAccent,
                    muted: muted,
                    border: fg.withAlphaComponent(isDark ? 0.20 : 0.16),
                    isDark: isDark
                )
            }

            return AdaTheme(
                bg: defaultBg,
                fg: defaultFg,
                accent: defaultAccent,
                liveDot: liveDot,
                warnAccent: warnAccent,
                muted: defaultMuted,
                border: defaultFg.withAlphaComponent(0.16),
                isDark: false
            )
        }

        // Default: Sequoia Dark Liquid Glass (matches sequoia-dock, quick-folders, flashcards & math-clock)
        let darkBg = colorFromHex("#0e0f14", fallback: NSColor(calibratedRed: 0.055, green: 0.059, blue: 0.078, alpha: 1.0))
        let darkFg = colorFromHex("#f4f5f8", fallback: NSColor(calibratedRed: 0.957, green: 0.961, blue: 0.973, alpha: 1.0))
        return AdaTheme(
            bg: darkBg,
            fg: darkFg,
            accent: liveDot,
            liveDot: liveDot,
            warnAccent: warnAccent,
            muted: darkFg.withAlphaComponent(0.52),
            border: NSColor.white.withAlphaComponent(0.20),
            isDark: true
        )
    }
}

// MARK: - Wake-Word Detector ("Ada" / "Hada") — Pure & Unit-Testable

struct WakeMatch {
    let command: String
}

struct WakeWordDetector {
    private static let greetingPrefixes: Set<String> = [
        "oye", "hola", "hey", "ey", "ok", "okay", "eh", "buenas"
    ]
    private static let directWakeTokens: Set<String> = [
        "ada", "hada"
    ]

    private static func fold(_ s: String) -> String {
        return s.folding(options: [.diacriticInsensitive, .caseInsensitive], locale: Locale(identifier: "es_MX"))
    }

    /// Scans a transcript for word-bounded "Ada" (or Spanish ASR homophone "Hada",
    /// or greeting + "a da"). Stops at the first wake trigger (advancing past
    /// immediately repeated wake tokens like "Ada, Ada, ...") so subsequent mentions
    /// of "Ada" inside the user's command (e.g., "Ada, cuéntame sobre Ada Lovelace")
    /// are preserved intact.
    static func detect(in transcript: String) -> WakeMatch? {
        let trimmed = transcript.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }

        let ns = trimmed as NSString
        guard let regex = try? NSRegularExpression(pattern: "[\\p{L}\\p{N}]+", options: []) else {
            return nil
        }
        let matches = regex.matches(in: trimmed, options: [], range: NSRange(location: 0, length: ns.length))
        guard !matches.isEmpty else { return nil }

        let tokens: [(folded: String, range: NSRange)] = matches.map { m in
            (fold(ns.substring(with: m.range)), m.range)
        }

        var wakeEndLocation: Int? = nil
        var nextIdx = 0

        var i = 0
        while i < tokens.count {
            let tok = tokens[i].folded
            if directWakeTokens.contains(tok) {
                wakeEndLocation = tokens[i].range.location + tokens[i].range.length
                nextIdx = i + 1
                break
            }
            // Match "<greeting> abba" (Apple ASR homophone for "hola Ada") only when preceded by a greeting word
            if greetingPrefixes.contains(tok),
               i + 1 < tokens.count,
               tokens[i + 1].folded == "abba" {
                wakeEndLocation = tokens[i + 1].range.location + tokens[i + 1].range.length
                nextIdx = i + 2
                break
            }
            // Match "<greeting> a da" (rare ASR split) only when preceded by a greeting word
            if greetingPrefixes.contains(tok),
               i + 2 < tokens.count,
               tokens[i + 1].folded == "a",
               tokens[i + 2].folded == "da" {
                wakeEndLocation = tokens[i + 2].range.location + tokens[i + 2].range.length
                nextIdx = i + 3
                break
            }
            i += 1
        }

        // Advance past immediately repeated wake prefixes (e.g. "Ada, oye Ada, ...")
        while wakeEndLocation != nil && nextIdx < tokens.count {
            var k = nextIdx
            while k < tokens.count && greetingPrefixes.contains(tokens[k].folded) {
                k += 1
            }
            if k < tokens.count && directWakeTokens.contains(tokens[k].folded) {
                wakeEndLocation = tokens[k].range.location + tokens[k].range.length
                nextIdx = k + 1
                continue
            }
            if k > nextIdx,
               k + 1 < tokens.count,
               tokens[k].folded == "a",
               tokens[k + 1].folded == "da" {
                wakeEndLocation = tokens[k + 1].range.location + tokens[k + 1].range.length
                nextIdx = k + 2
                continue
            }
            break
        }

        guard let endLoc = wakeEndLocation else { return nil }
        let tail = ns.substring(from: endLoc)
        let cleanTail = tail.trimmingCharacters(in: CharacterSet.whitespacesAndNewlines.union(CharacterSet(charactersIn: ",:;.-!?¿¡")))
        return WakeMatch(command: cleanTail)
    }

    /// Strips ONLY a leading wake prefix ("[greeting...] Ada[,:] ...") for hotkey-triggered
    /// active dictation, preserving mid-sentence occurrences like "quién fue Ada Lovelace".
    static func stripLeadingWake(from transcript: String) -> String {
        let trimmed = transcript.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return "" }

        let ns = trimmed as NSString
        guard let regex = try? NSRegularExpression(pattern: "[\\p{L}\\p{N}]+", options: []) else {
            return trimmed
        }
        let matches = regex.matches(in: trimmed, options: [], range: NSRange(location: 0, length: ns.length))
        guard !matches.isEmpty else { return trimmed }

        let tokens: [(folded: String, range: NSRange)] = matches.map { m in
            (fold(ns.substring(with: m.range)), m.range)
        }

        var idx = 0
        while idx < tokens.count && greetingPrefixes.contains(tokens[idx].folded) {
            idx += 1
        }

        var endLoc: Int? = nil
        if idx < tokens.count && directWakeTokens.contains(tokens[idx].folded) {
            endLoc = tokens[idx].range.location + tokens[idx].range.length
        } else if idx > 0,
                  idx < tokens.count,
                  tokens[idx].folded == "abba" {
            endLoc = tokens[idx].range.location + tokens[idx].range.length
        } else if idx > 0,
                  idx + 1 < tokens.count,
                  tokens[idx].folded == "a",
                  tokens[idx + 1].folded == "da" {
            endLoc = tokens[idx + 1].range.location + tokens[idx + 1].range.length
        }

        guard let loc = endLoc else { return trimmed }
        let tail = ns.substring(from: loc)
        return tail.trimmingCharacters(in: CharacterSet.whitespacesAndNewlines.union(CharacterSet(charactersIn: ",:;.-!?¿¡")))
    }
}

// MARK: - Streaming Sentence Chunker & Speech Sanitizer

struct AdaSentenceChunker {
    static let defaultMaxChars: Int = 650
    private static let minChunkChars: Int = 14
    private static let firstClauseTriggerChars: Int = 95
    private static let firstClauseMinChars: Int = 60

    private static let abbreviations: Set<String> = [
        "dr", "dra", "sr", "sra", "srta", "ing", "lic", "prof",
        "etc", "ej", "num", "núm", "tel", "vs", "fig", "cap",
        "vol", "p", "pp", "a", "m", "s", "u", "no", "dept", "av", "st", "mr", "mrs", "ms"
    ]

    let maxChars: Int
    private var emittedRawUTF16End: Int = 0
    private var lastRawText: String = ""
    private var totalSpokenChars: Int = 0
    private var capped: Bool = false
    private(set) var emittedAny: Bool = false
    private var emittedNormalized: [String] = []

    init(maxChars: Int = AdaSentenceChunker.defaultMaxChars) {
        self.maxChars = maxChars
    }

    mutating func reset() {
        emittedRawUTF16End = 0
        lastRawText = ""
        totalSpokenChars = 0
        capped = false
        emittedAny = false
        emittedNormalized.removeAll()
    }

    private static func regexReplace(_ text: String, pattern: String, template: String, options: NSRegularExpression.Options = []) -> String {
        guard let re = try? NSRegularExpression(pattern: pattern, options: options) else { return text }
        let range = NSRange(location: 0, length: (text as NSString).length)
        return re.stringByReplacingMatches(in: text, options: [], range: range, withTemplate: template)
    }

    static func sanitizeForSpeech(_ raw: String) -> String {
        guard !raw.isEmpty else { return "" }
        var s = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !s.isEmpty else { return "" }

        // Fenced code blocks
        s = regexReplace(s, pattern: "```[\\s\\S]*?```", template: " Código en pantalla. ")
        // Markdown links [label](url) -> label
        s = regexReplace(s, pattern: "\\[([^\\]]+)\\]\\((?:https?://|file://)[^)]+\\)", template: "$1")
        // Raw URLs (preserve trailing sentence punctuation)
        s = regexReplace(s, pattern: "https?://[^\\s)\\]>]*[^\\s)\\]>.,;:!?]", template: "el enlace en pantalla")
        s = regexReplace(s, pattern: "file://[^\\s)\\]>]*[^\\s)\\]>.,;:!?]", template: "el archivo en pantalla")
        s = regexReplace(s, pattern: "(?:^|(?<=\\s))(?:/Users/[^\\s.,;:!?)]+|~/[^\\s/]+/[^\\s.,;:!?)]+)", template: "el archivo en pantalla")
        // Markdown table separator lines and pipe delimiters
        s = regexReplace(s, pattern: "^\\s*\\|?[\\s:\\-]+\\|[\\s:\\-|]*$", template: "", options: [.anchorsMatchLines])
        s = regexReplace(s, pattern: "\\s*\\|\\s*", template: ", ")
        // Headings, blockquotes, list markers
        s = regexReplace(s, pattern: "^\\s{0,3}#{1,6}\\s+", template: "", options: [.anchorsMatchLines])
        s = regexReplace(s, pattern: "^\\s*>\\s?", template: "", options: [.anchorsMatchLines])
        s = regexReplace(s, pattern: "^\\s*[-*•+]\\s+", template: "", options: [.anchorsMatchLines])
        s = regexReplace(s, pattern: "^\\s*\\d+\\.\\s+", template: "", options: [.anchorsMatchLines])
        // Inline markdown
        s = regexReplace(s, pattern: "`([^`]+)`", template: "$1")
        s = regexReplace(s, pattern: "\\*\\*([^*]+)\\*\\*", template: "$1")
        s = regexReplace(s, pattern: "__([^_]+)__", template: "$1")
        s = regexReplace(s, pattern: "(?<!\\w)\\*([^*]+)\\*(?!\\w)", template: "$1")
        s = regexReplace(s, pattern: "(?<!\\w)_([^_]+)_(?!\\w)", template: "$1")
        s = regexReplace(s, pattern: "~~([^~]+)~~", template: "$1")
        // Collapse newlines into natural pauses
        s = regexReplace(s, pattern: "\\n{2,}", template: ". ")
        s = regexReplace(s, pattern: "\\n", template: ". ")
        s = regexReplace(s, pattern: "([.!?])\\s*\\.", template: "$1")
        s = regexReplace(s, pattern: ",\\s*,+", template: ",")
        s = regexReplace(s, pattern: "\\s+", template: " ")
        s = s.trimmingCharacters(in: CharacterSet.whitespacesAndNewlines.union(CharacterSet(charactersIn: ",;")))
        return s
    }

    private static func normalizeForComparison(_ text: String) -> String {
        let folded = text.folding(options: [.diacriticInsensitive, .caseInsensitive], locale: Locale(identifier: "es_MX"))
        let cleaned = regexReplace(folded, pattern: "[^a-z0-9\\s]+", template: " ")
        return regexReplace(cleaned, pattern: "\\s+", template: " ").trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private static func isWhitespace(_ ch: unichar) -> Bool {
        return ch == 0x20 || ch == 0x09 || ch == 0x0A || ch == 0x0D
    }

    private static func isDigit(_ ch: unichar) -> Bool {
        return ch >= 0x30 && ch <= 0x39
    }

    private static func isLetter(_ ch: unichar) -> Bool {
        if let scalar = UnicodeScalar(ch) {
            return CharacterSet.letters.contains(scalar)
        }
        return false
    }

    private static func shouldSkipDotSplit(ns: NSString, dotIdx: Int) -> Bool {
        let len = ns.length
        // Ellipses (".." or "...")
        if dotIdx > 0 && ns.character(at: dotIdx - 1) == 0x2E { return true }
        if dotIdx + 1 < len && ns.character(at: dotIdx + 1) == 0x2E { return true }
        // Decimal ("3.5")
        if dotIdx > 0 && dotIdx + 1 < len && isDigit(ns.character(at: dotIdx - 1)) && isDigit(ns.character(at: dotIdx + 1)) {
            return true
        }
        // Extract preceding token
        var start = dotIdx
        while start > 0 {
            let c = ns.character(at: start - 1)
            if isLetter(c) || isDigit(c) {
                start -= 1
            } else {
                break
            }
        }
        let tokenLen = dotIdx - start
        if tokenLen == 0 { return false }
        let token = ns.substring(with: NSRange(location: start, length: tokenLen)).lowercased()
        // Pure digits like "1." or "2."
        if token.allSatisfy({ $0.isASCII && $0.isNumber }) { return true }
        // Single-letter initial like "J."
        if token.count == 1 && token.unicodeScalars.allSatisfy({ CharacterSet.letters.contains($0) }) {
            return true
        }
        // Common abbreviations
        if abbreviations.contains(token) { return true }
        return false
    }

    /// Returns the UTF-16 index right after the boundary (end of sentence/paragraph, excluding trailing spaces).
    private static func findNextSentenceBoundary(in ns: NSString, from start: Int, allowFirstClauseSplit: Bool) -> (end: Int, consumeTo: Int)? {
        let len = ns.length
        var i = start
        while i < len {
            let c = ns.character(at: i)
            // Paragraph break "\n\n"
            if c == 0x0A && i + 1 < len && ns.character(at: i + 1) == 0x0A {
                var consume = i + 2
                while consume < len && isWhitespace(ns.character(at: consume)) {
                    consume += 1
                }
                let rawSlice = ns.substring(with: NSRange(location: start, length: i - start))
                if sanitizeForSpeech(rawSlice).count >= minChunkChars {
                    return (i, consume)
                }
                i = consume
                continue
            }
            // Sentence terminator (. ! ?) followed by whitespace
            if c == 0x2E || c == 0x21 || c == 0x3F {
                if c == 0x2E && shouldSkipDotSplit(ns: ns, dotIdx: i) {
                    i += 1
                    continue
                }
                // Consume any closing quotes/parens immediately after punctuation
                var end = i + 1
                while end < len {
                    let nc = ns.character(at: end)
                    if nc == 0x22 || nc == 0x27 || nc == 0x29 || nc == 0x5D || nc == 0x00BB || nc == 0x201D {
                        end += 1
                    } else {
                        break
                    }
                }
                if end < len && isWhitespace(ns.character(at: end)) {
                    var consume = end + 1
                    while consume < len && isWhitespace(ns.character(at: consume)) {
                        consume += 1
                    }
                    let rawSlice = ns.substring(with: NSRange(location: start, length: end - start))
                    if sanitizeForSpeech(rawSlice).count >= minChunkChars {
                        return (end, consume)
                    }
                }
            }
            i += 1
        }

        // Fast first-sentence clause fallback for very long opening sentences
        if allowFirstClauseSplit && (len - start) >= firstClauseTriggerChars {
            var k = start + firstClauseMinChars
            while k < len {
                let c = ns.character(at: k)
                if (c == 0x2C || c == 0x3B || c == 0x3A) && k + 1 < len && isWhitespace(ns.character(at: k + 1)) {
                    // Skip colons inside URLs like "https://"
                    if c == 0x3A && k + 1 < len && ns.character(at: k + 1) == 0x2F {
                        k += 1
                        continue
                    }
                    let end = k + 1
                    var consume = end + 1
                    while consume < len && isWhitespace(ns.character(at: consume)) {
                        consume += 1
                    }
                    let rawSlice = ns.substring(with: NSRange(location: start, length: end - start))
                    if sanitizeForSpeech(rawSlice).count >= firstClauseMinChars {
                        return (end, consume)
                    }
                }
                k += 1
            }
        }
        return nil
    }

    private static func hasUnclosedCodeFence(_ text: String) -> Bool {
        var count = 0
        var searchRange = text.startIndex..<text.endIndex
        while let r = text.range(of: "```", options: [], range: searchRange) {
            count += 1
            searchRange = r.upperBound..<text.endIndex
        }
        return (count % 2) == 1
    }

    private mutating func applyCapAndRecord(_ chunk: String) -> String? {
        let clean = chunk.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !clean.isEmpty, !capped else { return nil }

        let limit = maxChars > 40 ? (maxChars - 30) : maxChars
        let projected = totalSpokenChars + (totalSpokenChars > 0 ? 1 : 0) + clean.count
        if maxChars > 40 && projected > limit {
            let remaining = max(0, limit - totalSpokenChars - (totalSpokenChars > 0 ? 1 : 0))
            capped = true
            let suffix = "Te dejé el resto en pantalla."
            if remaining >= 18 {
                let prefix = String(clean.prefix(remaining))
                let cut: String
                if let dot = prefix.range(of: ". ", options: .backwards), prefix.distance(from: prefix.startIndex, to: dot.lowerBound) > remaining / 2 {
                    cut = String(prefix[..<dot.lowerBound]) + "."
                } else if let q = prefix.range(of: "? ", options: .backwards), prefix.distance(from: prefix.startIndex, to: q.lowerBound) > remaining / 2 {
                    cut = String(prefix[..<q.lowerBound]) + "?"
                } else if let ex = prefix.range(of: "! ", options: .backwards), prefix.distance(from: prefix.startIndex, to: ex.lowerBound) > remaining / 2 {
                    cut = String(prefix[..<ex.lowerBound]) + "!"
                } else if let sp = prefix.range(of: " ", options: .backwards) {
                    cut = String(prefix[..<sp.lowerBound]).trimmingCharacters(in: CharacterSet(charactersIn: ",;:")) + "."
                } else {
                    cut = prefix.trimmingCharacters(in: CharacterSet(charactersIn: ",;:")) + "."
                }
                let finalChunk = "\(cut) \(suffix)"
                totalSpokenChars += finalChunk.count
                emittedAny = true
                emittedNormalized.append(Self.normalizeForComparison(finalChunk))
                return finalChunk
            } else {
                totalSpokenChars += suffix.count
                emittedAny = true
                emittedNormalized.append(Self.normalizeForComparison(suffix))
                return suffix
            }
        }

        totalSpokenChars = projected
        emittedAny = true
        emittedNormalized.append(Self.normalizeForComparison(clean))
        return clean
    }

    mutating func feedDelta(_ accumulatedRaw: String) -> [String] {
        guard !capped else { return [] }
        if !lastRawText.isEmpty && !accumulatedRaw.hasPrefix(lastRawText) {
            if !emittedAny {
                emittedRawUTF16End = 0
            } else {
                return []
            }
        }
        lastRawText = accumulatedRaw

        if Self.hasUnclosedCodeFence(accumulatedRaw) {
            return []
        }

        let ns = accumulatedRaw as NSString
        guard emittedRawUTF16End < ns.length else { return [] }

        var out: [String] = []
        while emittedRawUTF16End < ns.length && !capped {
            guard let boundary = Self.findNextSentenceBoundary(
                in: ns,
                from: emittedRawUTF16End,
                allowFirstClauseSplit: !emittedAny
            ) else {
                break
            }
            let rawSlice = ns.substring(with: NSRange(location: emittedRawUTF16End, length: boundary.end - emittedRawUTF16End))
            emittedRawUTF16End = boundary.consumeTo
            let sanitized = Self.sanitizeForSpeech(rawSlice)
            if !sanitized.isEmpty, let cappedChunk = applyCapAndRecord(sanitized) {
                out.append(cappedChunk)
            }
        }
        return out
    }

    mutating func finish(finalDisplayText: String, fallbackSpokenText: String) -> [String] {
        guard !capped else { return [] }

        if !emittedAny {
            let source = fallbackSpokenText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                ? Self.sanitizeForSpeech(finalDisplayText)
                : fallbackSpokenText.trimmingCharacters(in: .whitespacesAndNewlines)
            var out: [String] = []
            for sentence in Self.splitSentences(source) {
                if let cappedChunk = applyCapAndRecord(sentence) {
                    out.append(cappedChunk)
                }
            }
            return out
        }

        if finalDisplayText.hasPrefix(lastRawText) {
            var out = feedDelta(finalDisplayText)
            let ns = finalDisplayText as NSString
            if !capped && emittedRawUTF16End < ns.length {
                let tailRaw = ns.substring(from: emittedRawUTF16End)
                emittedRawUTF16End = ns.length
                let sanitized = Self.sanitizeForSpeech(tailRaw)
                if !sanitized.isEmpty, let cappedChunk = applyCapAndRecord(sanitized) {
                    out.append(cappedChunk)
                }
            }
            return out
        }

        // Multi-step tool turn where result.response diverged from interim streamed deltas.
        let fallbackClean = fallbackSpokenText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            ? Self.sanitizeForSpeech(finalDisplayText)
            : Self.sanitizeForSpeech(fallbackSpokenText)
        let normFallback = Self.normalizeForComparison(fallbackClean)
        let normEmitted = emittedNormalized.joined(separator: " ")
        if normFallback.isEmpty || normEmitted.contains(normFallback) {
            return []
        }
        var out: [String] = []
        for sentence in Self.splitSentences(fallbackClean) {
            if let cappedChunk = applyCapAndRecord(sentence) {
                out.append(cappedChunk)
            }
        }
        return out
    }

    static func splitSentences(_ text: String) -> [String] {
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return [] }
        let ns = trimmed as NSString
        var rawChunks: [String] = []
        var cursor = 0
        while cursor < ns.length {
            guard let boundary = findNextSentenceBoundary(in: ns, from: cursor, allowFirstClauseSplit: false) else {
                let tail = ns.substring(from: cursor).trimmingCharacters(in: .whitespacesAndNewlines)
                if !tail.isEmpty {
                    rawChunks.append(tail)
                }
                break
            }
            let part = ns.substring(with: NSRange(location: cursor, length: boundary.end - cursor))
                .trimmingCharacters(in: .whitespacesAndNewlines)
            if !part.isEmpty {
                rawChunks.append(part)
            }
            cursor = boundary.consumeTo
        }
        if rawChunks.count <= 1 {
            return rawChunks
        }
        // Merge any tiny trailing fragment (< minChunkChars) into the previous chunk.
        var merged: [String] = []
        for chunk in rawChunks {
            if chunk.count < minChunkChars, let last = merged.popLast() {
                merged.append("\(last) \(chunk)")
            } else {
                merged.append(chunk)
            }
        }
        return merged
    }
}

// MARK: - Spanish Neural TTS (persistent streaming edge-tts worker with offline Apple fallback)

final class AdaSpeaker: NSObject, AVSpeechSynthesizerDelegate, AVAudioPlayerDelegate, @unchecked Sendable {
    private let synth = AVSpeechSynthesizer()
    private var currentUtterance: AVSpeechUtterance?
    private var audioPlayer: AVAudioPlayer?
    private var currentTempFile: URL?
    private let ttsQueue = DispatchQueue(label: "com.sequoia.ada.tts", qos: .userInitiated)

    // Persistent worker state (protected by workerLock)
    private let workerLock = NSLock()
    private var workerProcess: Process?
    private var workerStdin: FileHandle?
    private var workerStdout: FileHandle?
    private var workerBuffer = Data()
    private var workerReady = false
    private var isShuttingDown = false
    private var respawnAttempts = 0
    private var respawnWorkItem: DispatchWorkItem?

    // Main-thread streaming playback queue state
    private var speakToken: UInt64 = 0
    private var streamActive: Bool = false
    private var streamFinished: Bool = true
    private var nextEnqueueSeq: Int = 0
    private var nextPlaySeq: Int = 0
    private var chunkTexts: [Int: String] = [:]
    private var readyFiles: [Int: URL] = [:]
    private var failedSeqs: Set<Int> = []
    private var isUsingAppleForSession: Bool = false

    var onSpeakingChanged: ((Bool) -> Void)?
    var enabled: Bool = true
    var voiceID: String = kDefaultVoiceID
    var speechRate: Double = kDefaultSpeechRate
    private(set) var isSpeaking: Bool = false

    private var workerScriptPath: String {
        (NSHomeDirectory() as NSString).appendingPathComponent("Scripts/ada/ada_tts_worker.py")
    }

    override init() {
        super.init()
        synth.delegate = self
    }

    private func resolveEdgePythonBinary() -> String? {
        let fm = FileManager.default
        let edgeCandidates = [
            (NSHomeDirectory() as NSString).appendingPathComponent(".local/bin/edge-tts"),
            "/opt/homebrew/bin/edge-tts",
            "/usr/local/bin/edge-tts"
        ]
        for bin in edgeCandidates where fm.isReadableFile(atPath: bin) {
            if let data = try? Data(contentsOf: URL(fileURLWithPath: bin)),
               let content = String(data: data.prefix(256), encoding: .utf8),
               let firstLine = content.components(separatedBy: .newlines).first,
               firstLine.hasPrefix("#!") {
                let shebang = String(firstLine.dropFirst(2)).trimmingCharacters(in: .whitespaces)
                let candidate = shebang.components(separatedBy: " ").first ?? ""
                if !candidate.isEmpty && fm.isExecutableFile(atPath: candidate) {
                    return candidate
                }
            }
        }
        let fallback = (NSHomeDirectory() as NSString).appendingPathComponent(".local/share/uv/tools/edge-tts/bin/python")
        if fm.isExecutableFile(atPath: fallback) {
            return fallback
        }
        return nil
    }

    func startWorker() {
        ttsQueue.async { [weak self] in
            guard let self = self else { return }
            self.workerLock.lock()
            self.isShuttingDown = false
            self.respawnAttempts = 0
            self.ensureWorkerLocked()
            self.workerLock.unlock()
        }
    }

    func shutdown() {
        workerLock.lock()
        isShuttingDown = true
        respawnWorkItem?.cancel()
        respawnWorkItem = nil
        if let inp = workerStdin, let data = try? JSONSerialization.data(withJSONObject: ["cmd": "quit"]) {
            var line = data
            line.append(0x0A)
            try? inp.write(contentsOf: line)
        }
        killWorkerLocked()
        workerLock.unlock()
    }

    private func killWorkerLocked() {
        let proc = workerProcess
        let out = workerStdout
        let inp = workerStdin
        workerProcess = nil
        workerStdout = nil
        workerStdin = nil
        workerReady = false
        workerBuffer.removeAll(keepingCapacity: false)

        out?.readabilityHandler = nil
        try? inp?.close()
        if let p = proc, p.isRunning {
            p.terminate()
        }
    }

    @discardableResult
    private func ensureWorkerLocked() -> Bool {
        if let p = workerProcess, p.isRunning {
            return true
        }
        killWorkerLocked()
        guard !isShuttingDown else { return false }

        let scriptPath = workerScriptPath
        guard FileManager.default.isReadableFile(atPath: scriptPath),
              let pythonBin = resolveEdgePythonBinary() else {
            adaLog("tts-worker unavailable (python or ada_tts_worker.py missing)")
            return false
        }

        let proc = Process()
        proc.executableURL = URL(fileURLWithPath: pythonBin)
        proc.arguments = ["-u", scriptPath]

        var env = ProcessInfo.processInfo.environment
        let extra = "/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:\(NSHomeDirectory())/.local/bin"
        env["PATH"] = extra + ":" + (env["PATH"] ?? "")
        proc.environment = env

        let inPipe = Pipe()
        let outPipe = Pipe()
        proc.standardInput = inPipe
        proc.standardOutput = outPipe
        proc.standardError = FileHandle.nullDevice

        do {
            try proc.run()
        } catch {
            adaLog("No pude iniciar ada_tts_worker.py: \(error.localizedDescription)")
            return false
        }

        let outHandle = outPipe.fileHandleForReading
        workerProcess = proc
        workerStdin = inPipe.fileHandleForWriting
        workerStdout = outHandle
        workerReady = false

        outHandle.readabilityHandler = { [weak self, weak proc] handle in
            let chunk = handle.availableData
            guard let self = self, let proc = proc else { return }
            self.handleWorkerChunk(chunk, from: proc)
        }
        return true
    }

    private func handleWorkerChunk(_ chunk: Data, from proc: Process) {
        if chunk.isEmpty {
            workerLock.lock()
            guard workerProcess === proc else {
                workerLock.unlock()
                return
            }
            killWorkerLocked()
            let shouldRespawn = !isShuttingDown && respawnAttempts < 5
            if shouldRespawn {
                respawnAttempts += 1
                let delay = min(4.0, 0.5 * Double(respawnAttempts))
                respawnWorkItem?.cancel()
                let item = DispatchWorkItem { [weak self] in
                    guard let self = self else { return }
                    self.workerLock.lock()
                    if !self.isShuttingDown {
                        self.ensureWorkerLocked()
                    }
                    self.workerLock.unlock()
                }
                respawnWorkItem = item
                ttsQueue.asyncAfter(deadline: .now() + delay, execute: item)
            }
            workerLock.unlock()

            DispatchQueue.main.async { [weak self] in
                guard let self = self, self.streamActive, !self.isUsingAppleForSession else { return }
                let tok = self.speakToken
                for seq in self.nextPlaySeq..<self.nextEnqueueSeq {
                    if self.readyFiles[seq] == nil && !self.failedSeqs.contains(seq) {
                        self.failedSeqs.insert(seq)
                    }
                }
                self.advancePlaybackIfNeeded(token: tok)
            }
            return
        }

        var events: [[String: Any]] = []
        workerLock.lock()
        guard workerProcess === proc else {
            workerLock.unlock()
            return
        }
        workerBuffer.append(chunk)

        while let nlRange = workerBuffer.range(of: Data([0x0A])) {
            let lineData = workerBuffer.subdata(in: workerBuffer.startIndex..<nlRange.lowerBound)
            workerBuffer.removeSubrange(workerBuffer.startIndex..<nlRange.upperBound)
            guard !lineData.isEmpty,
                  let obj = try? JSONSerialization.jsonObject(with: lineData) as? [String: Any] else {
                continue
            }
            if (obj["event"] as? String) == "ready" {
                workerReady = true
                respawnAttempts = 0
                continue
            }
            events.append(obj)
        }
        workerLock.unlock()

        for obj in events {
            let ev = (obj["event"] as? String) ?? ""
            guard ev == "done" || ev == "error",
                  let tokNum = obj["token"] as? Int,
                  let seq = obj["seq"] as? Int else {
                continue
            }
            let tok = UInt64(bitPattern: Int64(tokNum))
            if ev == "done", let path = obj["path"] as? String {
                DispatchQueue.main.async { [weak self] in
                    guard let self = self else { return }
                    guard self.speakToken == tok, self.enabled, self.streamActive else {
                        try? FileManager.default.removeItem(atPath: path)
                        return
                    }
                    self.readyFiles[seq] = URL(fileURLWithPath: path)
                    self.advancePlaybackIfNeeded(token: tok)
                }
            } else if ev == "error" {
                let errStr = (obj["error"] as? String) ?? "unknown"
                DispatchQueue.main.async { [weak self] in
                    guard let self = self else { return }
                    guard self.speakToken == tok else { return }
                    adaLog("tts-worker chunk \(seq) error: \(errStr) -> fallback Apple local")
                    self.failedSeqs.insert(seq)
                    self.advancePlaybackIfNeeded(token: tok)
                }
            }
        }
    }

    private func sendWorkerCommandAsync(_ dict: [String: Any], onFailure: (() -> Void)? = nil) {
        ttsQueue.async { [weak self] in
            guard let self = self else { return }
            self.workerLock.lock()
            let ok = self.ensureWorkerLocked()
            guard ok, let stdin = self.workerStdin,
                  let data = try? JSONSerialization.data(withJSONObject: dict) else {
                self.workerLock.unlock()
                if let cb = onFailure {
                    DispatchQueue.main.async(execute: cb)
                }
                return
            }
            var line = data
            line.append(0x0A)
            do {
                try stdin.write(contentsOf: line)
                self.workerLock.unlock()
            } catch {
                adaLog("tts-worker write error: \(error.localizedDescription)")
                self.killWorkerLocked()
                self.workerLock.unlock()
                if let cb = onFailure {
                    DispatchQueue.main.async(execute: cb)
                }
            }
        }
    }

    private func preferredAppleVoice(preferredID: String? = nil) -> AVSpeechSynthesisVoice? {
        let voices = AVSpeechSynthesisVoice.speechVoices()

        if let pid = preferredID, !pid.isEmpty,
           let exact = voices.first(where: { $0.identifier == pid }) {
            return exact
        }
        // 1. Prefer installed Apple Neural female Mexican Spanish voice (Carmen)
        if let carmen = voices.first(where: { $0.identifier == "com.apple.ttsbundle.gryphon-neural_Carmen_es-MX_premium" }) {
            return carmen
        }
        // 2. Any premium/enhanced es-MX voice
        let esMX = voices.filter { $0.language.lowercased() == "es-mx" }
        if let best = esMX.sorted(by: { $0.quality.rawValue > $1.quality.rawValue }).first(where: { $0.quality.rawValue >= 2 }) {
            return best
        }
        // 3. Paulina es-MX
        if let paulina = esMX.first(where: { $0.name.lowercased().contains("paulina") }) {
            return paulina
        }
        if let anyMX = esMX.first {
            return anyMX
        }
        return AVSpeechSynthesisVoice(language: "es-MX") ?? AVSpeechSynthesisVoice(language: "es-ES")
    }

    private func cleanupAudioPlayer() {
        audioPlayer?.stop()
        audioPlayer?.delegate = nil
        audioPlayer = nil
        if let tmp = currentTempFile {
            try? FileManager.default.removeItem(at: tmp)
            currentTempFile = nil
        }
    }

    private func cleanupQueuedFiles() {
        for (_, url) in readyFiles {
            try? FileManager.default.removeItem(at: url)
        }
        readyFiles.removeAll()
        chunkTexts.removeAll()
        failedSeqs.removeAll()
    }

    private func speakWithAppleChunk(_ text: String, token: UInt64, preferredID: String? = nil) {
        guard speakToken == token, enabled else { return }
        let utt = AVSpeechUtterance(string: text)
        utt.voice = preferredAppleVoice(preferredID: preferredID)
        let clampedRate = min(1.60, max(0.80, speechRate))
        utt.rate = Float(min(0.66, max(0.42, 0.50 + (clampedRate - 1.0) * 0.22)))
        utt.pitchMultiplier = 1.02
        utt.preUtteranceDelay = 0.02
        utt.postUtteranceDelay = 0.04
        currentUtterance = utt
        synth.speak(utt)
    }

    private func stopInternal(notifyIfChanged: Bool) {
        let prevTok = speakToken
        speakToken &+= 1
        streamActive = false
        streamFinished = true
        nextEnqueueSeq = 0
        nextPlaySeq = 0

        sendWorkerCommandAsync(["cmd": "cancel", "token": Int(bitPattern: UInt(prevTok))])
        cleanupAudioPlayer()
        cleanupQueuedFiles()
        currentUtterance = nil
        let hadSynth = synth.isSpeaking || synth.isPaused
        if hadSynth {
            synth.stopSpeaking(at: .immediate)
        }
        if hadSynth || isSpeaking {
            isSpeaking = false
            if notifyIfChanged {
                onSpeakingChanged?(false)
            }
        }
    }

    func beginStreamSession() {
        guard enabled else { return }
        stopInternal(notifyIfChanged: isSpeaking)
        streamActive = true
        streamFinished = false
        nextEnqueueSeq = 0
        nextPlaySeq = 0
        isUsingAppleForSession = !voiceID.hasPrefix("edge:")
    }

    func enqueueStreamChunk(_ text: String) {
        let clean = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard enabled, !clean.isEmpty, streamActive else { return }

        let seq = nextEnqueueSeq
        nextEnqueueSeq += 1
        chunkTexts[seq] = clean
        let tok = speakToken

        if isUsingAppleForSession {
            advancePlaybackIfNeeded(token: tok)
            return
        }

        let edgeVoice = String(voiceID.dropFirst(5))
        let rateMult = min(1.60, max(0.80, speechRate))
        let pct = max(-30, min(75, Int(round((rateMult - 1.0) * 100.0))))
        let rateArg = pct >= 0 ? "+\(pct)%" : "\(pct)%"
        let tmpURL = FileManager.default.temporaryDirectory
            .appendingPathComponent("ada_tts_\(tok)_\(seq)_\(UUID().uuidString.prefix(5)).mp3")

        let payload: [String: Any] = [
            "cmd": "synth",
            "token": Int(bitPattern: UInt(tok)),
            "seq": seq,
            "text": clean,
            "voice": edgeVoice,
            "rate": rateArg,
            "out": tmpURL.path
        ]
        sendWorkerCommandAsync(payload) { [weak self] in
            guard let self = self, self.speakToken == tok else { return }
            self.failedSeqs.insert(seq)
            self.advancePlaybackIfNeeded(token: tok)
        }
    }

    @discardableResult
    func finishStreamSession() -> Bool {
        streamFinished = true
        let hasAny = nextEnqueueSeq > 0
        advancePlaybackIfNeeded(token: speakToken)
        return hasAny && enabled
    }

    private func advancePlaybackIfNeeded(token: UInt64) {
        guard speakToken == token, enabled else { return }
        if audioPlayer != nil || currentUtterance != nil {
            return
        }

        while nextPlaySeq < nextEnqueueSeq {
            if isUsingAppleForSession {
                guard let txt = chunkTexts[nextPlaySeq] else {
                    nextPlaySeq += 1
                    continue
                }
                let appleID = voiceID.hasPrefix("apple:") ? String(voiceID.dropFirst(6)) : nil
                if !isSpeaking {
                    isSpeaking = true
                    onSpeakingChanged?(true)
                }
                speakWithAppleChunk(txt, token: token, preferredID: appleID)
                return
            }

            if let url = readyFiles.removeValue(forKey: nextPlaySeq) {
                do {
                    let player = try AVAudioPlayer(contentsOf: url)
                    player.delegate = self
                    self.audioPlayer = player
                    self.currentTempFile = url
                    player.prepareToPlay()
                    if player.play() {
                        if !isSpeaking {
                            isSpeaking = true
                            onSpeakingChanged?(true)
                        }
                        return
                    }
                    adaLog("AVAudioPlayer play() returned false for chunk \(nextPlaySeq)")
                    cleanupAudioPlayer()
                } catch {
                    adaLog("AVAudioPlayer error chunk \(nextPlaySeq): \(error.localizedDescription)")
                    try? FileManager.default.removeItem(at: url)
                    cleanupAudioPlayer()
                }
                failedSeqs.insert(nextPlaySeq)
            }

            if failedSeqs.remove(nextPlaySeq) != nil {
                guard let txt = chunkTexts[nextPlaySeq] else {
                    nextPlaySeq += 1
                    continue
                }
                if !isSpeaking {
                    isSpeaking = true
                    onSpeakingChanged?(true)
                }
                speakWithAppleChunk(txt, token: token)
                return
            }

            // Next chunk is still synthesizing in the persistent worker.
            return
        }

        if nextPlaySeq >= nextEnqueueSeq && streamFinished {
            streamActive = false
            cleanupQueuedFiles()
            if isSpeaking {
                isSpeaking = false
                onSpeakingChanged?(false)
            }
        }
    }

    func speak(_ text: String) {
        let clean = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard enabled, !clean.isEmpty else { return }
        beginStreamSession()
        for sentence in AdaSentenceChunker.splitSentences(clean) {
            enqueueStreamChunk(sentence)
        }
        finishStreamSession()
    }

    func stop() {
        stopInternal(notifyIfChanged: true)
    }

    func audioPlayerDidFinishPlaying(_ player: AVAudioPlayer, successfully flag: Bool) {
        DispatchQueue.main.async {
            guard player === self.audioPlayer else { return }
            self.cleanupAudioPlayer()
            self.nextPlaySeq += 1
            self.advancePlaybackIfNeeded(token: self.speakToken)
        }
    }

    func audioPlayerDecodeErrorDidOccur(_ player: AVAudioPlayer, error: Error?) {
        DispatchQueue.main.async {
            guard player === self.audioPlayer else { return }
            adaLog("AVAudioPlayer decode error: \(error?.localizedDescription ?? "unknown")")
            self.cleanupAudioPlayer()
            self.nextPlaySeq += 1
            self.advancePlaybackIfNeeded(token: self.speakToken)
        }
    }

    func speechSynthesizer(_ synthesizer: AVSpeechSynthesizer, didFinish utterance: AVSpeechUtterance) {
        DispatchQueue.main.async {
            guard utterance === self.currentUtterance else { return }
            self.currentUtterance = nil
            self.nextPlaySeq += 1
            self.advancePlaybackIfNeeded(token: self.speakToken)
        }
    }

    func speechSynthesizer(_ synthesizer: AVSpeechSynthesizer, didCancel utterance: AVSpeechUtterance) {
        DispatchQueue.main.async {
            guard utterance === self.currentUtterance else { return }
            self.currentUtterance = nil
            if !self.streamActive {
                self.isSpeaking = false
                self.onSpeakingChanged?(false)
            }
        }
    }
}

// MARK: - On-Device Speech & Wake-Word Engine ("Ada")

enum SpeechMode: Equatable {
    case idle
    case wakeStandby
    case activeListening
}

final class AdaSpeechEngine: NSObject {
    private let recognizer: SFSpeechRecognizer?
    private let audioEngine = AVAudioEngine()
    private var recognitionRequest: SFSpeechAudioBufferRecognitionRequest?
    private var recognitionTask: SFSpeechRecognitionTask?
    private var tapInstalled = false
    private var sessionToken: UInt64 = 0

    private var rotateTimer: Timer?
    private var silenceTimer: Timer?
    private var noSpeechTimer: Timer?
    private var retryWorkItem: DispatchWorkItem?
    private var consecutiveErrors = 0

    private(set) var mode: SpeechMode = .idle
    private var suspendedForTTS = false
    private var suspendedForSleep = false
    private var modeBeforeTTS: SpeechMode = .idle
    private var activeCameFromWakeStandby = false
    private var lastCapturedText = ""
    private var sessionStartedAt: CFAbsoluteTime = 0

    // Synchronized state shared with CoreAudio's realtime tap thread
    private let tapLock = NSLock()
    private var tapActiveListening = false
    private var tapLastLevelReport: CFAbsoluteTime = 0
    private var tapLastVoiceAt: CFAbsoluteTime = 0
    private var silenceExtendedOnce = false
    private let silenceCommitInterval: TimeInterval = 0.68

    // Callbacks (always delivered on main queue)
    var shouldResumeWakeStandby: (() -> Bool)?
    var onWakeTriggered: ((String) -> Void)?
    var onPartialTranscript: ((String) -> Void)?
    var onFinalCommand: ((String) -> Void)?
    var onListeningTimeout: (() -> Void)?
    var onAudioLevel: ((CGFloat) -> Void)?
    var onPermissionError: ((String) -> Void)?
    var onDictationDisabled: ((String) -> Void)?
    var onModeChanged: ((SpeechMode) -> Void)?

    static func isDictationDisabledError(_ error: Error) -> Bool {
        let ns = error as NSError
        if ns.domain == "kLSRErrorDomain" && ns.code == 201 {
            return true
        }
        let desc = ns.localizedDescription.lowercased()
        return desc.contains("siri and dictation are disabled") || desc.contains("dictation is disabled")
    }

    private let contextualTerms = [
        "Ada", "Oye Ada", "Hola Ada",
        "Pomodoro", "Modo lectura", "Modo lock", "Modo profundo",
        "Kandly", "Obsidian", "Notion", "AeroSpace", "YouTube",
        "Antigravity", "Neon", "Wallpaper", "Ecualizador"
    ]

    override init() {
        self.recognizer = SFSpeechRecognizer(locale: Locale(identifier: "es-MX"))
            ?? SFSpeechRecognizer(locale: Locale(identifier: "es-ES"))
        super.init()

        NotificationCenter.default.addObserver(
            self,
            selector: #selector(handleAudioConfigChange),
            name: .AVAudioEngineConfigurationChange,
            object: audioEngine
        )
        NSWorkspace.shared.notificationCenter.addObserver(
            self,
            selector: #selector(handleSystemWillSleep),
            name: NSWorkspace.willSleepNotification,
            object: nil
        )
        NSWorkspace.shared.notificationCenter.addObserver(
            self,
            selector: #selector(handleSystemDidWake),
            name: NSWorkspace.didWakeNotification,
            object: nil
        )
    }

    deinit {
        NotificationCenter.default.removeObserver(self)
        NSWorkspace.shared.notificationCenter.removeObserver(self)
        stopAll()
    }

    static func permissionSummary() -> (mic: AVAuthorizationStatus, speech: SFSpeechRecognizerAuthorizationStatus) {
        return (AVCaptureDevice.authorizationStatus(for: .audio), SFSpeechRecognizer.authorizationStatus())
    }

    func requestPermissions(completion: @escaping (Bool, String?) -> Void) {
        let checkSpeech: () -> Void = {
            let st = SFSpeechRecognizer.authorizationStatus()
            switch st {
            case .authorized:
                DispatchQueue.main.async { completion(true, nil) }
            case .notDetermined:
                SFSpeechRecognizer.requestAuthorization { newStatus in
                    DispatchQueue.main.async {
                        if newStatus == .authorized {
                            completion(true, nil)
                        } else {
                            completion(false, "Activa Reconocimiento de Voz para Ada en Ajustes del Sistema > Privacidad y seguridad.")
                        }
                    }
                }
            default:
                DispatchQueue.main.async {
                    completion(false, "Permiso de Reconocimiento de Voz denegado. Ábrelo en Privacidad y seguridad.")
                }
            }
        }

        let micStatus = AVCaptureDevice.authorizationStatus(for: .audio)
        switch micStatus {
        case .authorized:
            checkSpeech()
        case .notDetermined:
            AVCaptureDevice.requestAccess(for: .audio) { granted in
                if granted {
                    checkSpeech()
                } else {
                    DispatchQueue.main.async {
                        completion(false, "Activa el permiso de Micrófono para Ada en Ajustes del Sistema > Privacidad y seguridad.")
                    }
                }
            }
        default:
            DispatchQueue.main.async {
                completion(false, "Permiso de Micrófono denegado para Ada. Ábrelo en Privacidad y seguridad.")
            }
        }
    }

    func startWakeStandby() {
        guard !suspendedForSleep else { return }
        suspendedForTTS = false
        sessionToken &+= 1
        let reqToken = sessionToken
        requestPermissions { [weak self] ok, err in
            guard let self = self, self.sessionToken == reqToken, !self.suspendedForSleep, !self.suspendedForTTS else { return }
            if !ok {
                self.setMode(.idle)
                if let err = err { self.onPermissionError?(err) }
                return
            }
            if let allow = self.shouldResumeWakeStandby, !allow() {
                self.setMode(.idle)
                return
            }
            self.beginSession(mode: .wakeStandby, initialText: "")
        }
    }

    func startActiveListening(initialCommand: String = "", noSpeechTimeout: TimeInterval = 6.5) {
        suspendedForTTS = false
        suspendedForSleep = false
        sessionToken &+= 1
        let reqToken = sessionToken
        requestPermissions { [weak self] ok, err in
            guard let self = self, self.sessionToken == reqToken else { return }
            if !ok {
                self.setMode(.idle)
                if let err = err { self.onPermissionError?(err) }
                return
            }
            self.beginSession(mode: .activeListening, initialText: initialCommand, noSpeechTimeout: noSpeechTimeout)
        }
    }

    func stopAll() {
        suspendedForTTS = false
        teardownPipeline()
        setMode(.idle)
    }

    func suspendForTTS() {
        guard !suspendedForTTS else { return }
        modeBeforeTTS = mode
        suspendedForTTS = true
        if mode != .idle {
            teardownPipeline()
            setMode(.idle)
        } else {
            invalidateTimers()
        }
    }

    func resumeAfterTTS(wakeEnabled: Bool) {
        guard suspendedForTTS else { return }
        suspendedForTTS = false
        guard wakeEnabled, !suspendedForSleep, (modeBeforeTTS == .wakeStandby || mode == .idle) else { return }
        retryWorkItem?.cancel()
        let item = DispatchWorkItem { [weak self] in
            guard let self = self, !self.suspendedForTTS, !self.suspendedForSleep, self.mode == .idle else { return }
            if let allow = self.shouldResumeWakeStandby, !allow() { return }
            self.beginSession(mode: .wakeStandby, initialText: "")
        }
        retryWorkItem = item
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.42, execute: item)
    }

    func commitCurrentCommandNow() {
        guard mode == .activeListening else { return }
        let captured = lastCapturedText.trimmingCharacters(in: .whitespacesAndNewlines)
        teardownPipeline()
        setMode(.idle)
        if !captured.isEmpty {
            onFinalCommand?(captured)
        } else {
            onListeningTimeout?()
        }
    }

    private func setMode(_ newMode: SpeechMode) {
        tapLock.lock()
        tapActiveListening = (newMode == .activeListening)
        tapLock.unlock()
        if mode != newMode {
            mode = newMode
            onModeChanged?(newMode)
        }
    }

    private func invalidateTimers() {
        rotateTimer?.invalidate()
        rotateTimer = nil
        silenceTimer?.invalidate()
        silenceTimer = nil
        noSpeechTimer?.invalidate()
        noSpeechTimer = nil
        retryWorkItem?.cancel()
        retryWorkItem = nil
    }

    private func teardownPipeline() {
        sessionToken &+= 1
        invalidateTimers()

        recognitionRequest?.endAudio()
        recognitionRequest = nil
        recognitionTask?.cancel()
        recognitionTask = nil

        if tapInstalled {
            audioEngine.inputNode.removeTap(onBus: 0)
            tapInstalled = false
        }
        if audioEngine.isRunning {
            audioEngine.stop()
        }
        onAudioLevel?(0.0)
    }

    private func beginSession(mode targetMode: SpeechMode, initialText: String, noSpeechTimeout: TimeInterval = 6.5) {
        teardownPipeline()
        guard let recognizer = recognizer, recognizer.isAvailable else {
            onPermissionError?("El motor de voz es-MX no está disponible en este momento.")
            setMode(.idle)
            return
        }

        let currentToken = sessionToken
        lastCapturedText = initialText
        activeCameFromWakeStandby = false
        sessionStartedAt = CFAbsoluteTimeGetCurrent()
        setMode(targetMode)

        let req = SFSpeechAudioBufferRecognitionRequest()
        req.shouldReportPartialResults = true
        req.contextualStrings = contextualTerms
        if recognizer.supportsOnDeviceRecognition {
            req.requiresOnDeviceRecognition = true
        }
        if #available(macOS 13.0, *) {
            req.addsPunctuation = (targetMode == .activeListening)
        }
        self.recognitionRequest = req

        let inputNode = audioEngine.inputNode
        let format = inputNode.outputFormat(forBus: 0)
        guard format.sampleRate > 0 && format.channelCount > 0 else {
            scheduleRestart(targetMode: targetMode, delay: 0.7)
            return
        }

        inputNode.installTap(onBus: 0, bufferSize: 1024, format: format) { [weak self, weak req] buffer, _ in
            req?.append(buffer)
            guard let self = self else { return }
            let now = CFAbsoluteTimeGetCurrent()
            self.tapLock.lock()
            let active = self.tapActiveListening
            let shouldReport = active && (now - self.tapLastLevelReport >= 0.045)
            if shouldReport {
                self.tapLastLevelReport = now
            }
            self.tapLock.unlock()
            guard shouldReport else { return }
            let lvl = Self.computeRMS(buffer: buffer)
            if lvl > 0.08 {
                self.tapLock.lock()
                self.tapLastVoiceAt = now
                self.tapLock.unlock()
            }
            DispatchQueue.main.async {
                if self.mode == .activeListening {
                    self.onAudioLevel?(lvl)
                }
            }
        }
        tapInstalled = true

        audioEngine.prepare()
        do {
            try audioEngine.start()
        } catch {
            adaLog("audioEngine.start error (\(targetMode)): \(error.localizedDescription)")
            teardownPipeline()
            scheduleRestart(targetMode: targetMode, delay: 1.2)
            return
        }

        if targetMode == .wakeStandby {
            // Recycle on-device task every 42s (safely under Apple's 60s task cap)
            rotateTimer = Timer.scheduledTimer(withTimeInterval: 42.0, repeats: false) { [weak self] _ in
                guard let self = self, self.sessionToken == currentToken, self.mode == .wakeStandby else { return }
                self.beginSession(mode: .wakeStandby, initialText: "")
            }
        } else if targetMode == .activeListening {
            if !initialText.isEmpty {
                silenceExtendedOnce = false
                resetSilenceTimer(token: currentToken, interval: silenceCommitInterval)
            } else {
                noSpeechTimer = Timer.scheduledTimer(withTimeInterval: noSpeechTimeout, repeats: false) { [weak self] _ in
                    guard let self = self, self.sessionToken == currentToken, self.mode == .activeListening else { return }
                    self.teardownPipeline()
                    self.setMode(.idle)
                    self.onListeningTimeout?()
                }
            }
        }

        recognitionTask = recognizer.recognitionTask(with: req) { [weak self] result, error in
            DispatchQueue.main.async {
                guard let self = self, self.sessionToken == currentToken else { return }

                if let result = result {
                    let transcript = result.bestTranscription.formattedString
                    self.handleTranscript(transcript, isFinal: result.isFinal, token: currentToken)
                }

                // handleTranscript may have recycled or ended this session (bumping sessionToken)
                guard self.sessionToken == currentToken else { return }

                if error != nil || (result?.isFinal == true) {
                    if let err = error {
                        if Self.isDictationDisabledError(err) {
                            let ns = err as NSError
                            adaLog("Speech fatal: \(ns.domain) code=\(ns.code) \(ns.localizedDescription)")
                            self.teardownPipeline()
                            self.setMode(.idle)
                            self.onDictationDisabled?(
                                "Activa «Dictado» en Ajustes del Sistema > Teclado > Dictado para que Ada pueda escucharte localmente (no necesitas activar Siri)."
                            )
                            return
                        }
                        if (CFAbsoluteTimeGetCurrent() - self.sessionStartedAt) >= 4.0 {
                            self.consecutiveErrors = 0
                        }
                        if self.consecutiveErrors < 3 {
                            let ns = err as NSError
                            adaLog("Speech error (\(self.mode)): \(ns.domain) code=\(ns.code) \(ns.localizedDescription)")
                        }
                    } else {
                        self.consecutiveErrors = 0
                    }

                    if self.mode == .wakeStandby {
                        self.scheduleRestart(targetMode: .wakeStandby, delay: error == nil ? 0.25 : self.backoffDelay())
                    } else if self.mode == .activeListening {
                        let cmd = self.lastCapturedText.trimmingCharacters(in: .whitespacesAndNewlines)
                        self.teardownPipeline()
                        self.setMode(.idle)
                        if !cmd.isEmpty {
                            self.onFinalCommand?(cmd)
                        } else {
                            self.onListeningTimeout?()
                        }
                    }
                }
            }
        }
    }

    private func handleTranscript(_ transcript: String, isFinal: Bool, token: UInt64) {
        if !transcript.isEmpty {
            consecutiveErrors = 0
        }
        if mode == .wakeStandby {
            if let match = WakeWordDetector.detect(in: transcript) {
                let trailing = match.command
                let age = CFAbsoluteTimeGetCurrent() - sessionStartedAt
                if trailing.isEmpty && (age >= 30.0 || isFinal) {
                    // Task is old (>30s) or already finalized on bare "Ada": start a fresh active session.
                    beginSession(mode: .activeListening, initialText: "")
                    onWakeTriggered?("")
                } else {
                    // Transition in-place on the live audio stream (0ms clipped speech!).
                    rotateTimer?.invalidate()
                    rotateTimer = nil
                    activeCameFromWakeStandby = true
                    lastCapturedText = trailing
                    setMode(.activeListening)
                    onWakeTriggered?(trailing)
                    if trailing.isEmpty {
                        noSpeechTimer?.invalidate()
                        noSpeechTimer = Timer.scheduledTimer(withTimeInterval: 6.5, repeats: false) { [weak self] _ in
                            guard let self = self, self.sessionToken == token, self.mode == .activeListening else { return }
                            self.teardownPipeline()
                            self.setMode(.idle)
                            self.onListeningTimeout?()
                        }
                    } else if isFinal {
                        teardownPipeline()
                        setMode(.idle)
                        onFinalCommand?(trailing)
                    } else {
                        onPartialTranscript?(trailing)
                        silenceExtendedOnce = false
                        resetSilenceTimer(token: token, interval: silenceCommitInterval)
                    }
                }
            }
            return
        }

        if mode == .activeListening {
            // In-place wake transition strips up to the triggering wake word; hotkey dictation only strips a leading wake prefix.
            let effective: String
            if activeCameFromWakeStandby {
                if let match = WakeWordDetector.detect(in: transcript) {
                    effective = match.command
                } else {
                    effective = transcript.trimmingCharacters(in: .whitespacesAndNewlines)
                }
            } else {
                effective = WakeWordDetector.stripLeadingWake(from: transcript)
            }

            if !effective.isEmpty {
                noSpeechTimer?.invalidate()
                noSpeechTimer = nil
                if effective != lastCapturedText {
                    lastCapturedText = effective
                    silenceExtendedOnce = false
                    onPartialTranscript?(effective)
                }
                resetSilenceTimer(token: token, interval: silenceCommitInterval)
                if isFinal {
                    let cmd = lastCapturedText
                    teardownPipeline()
                    setMode(.idle)
                    onFinalCommand?(cmd)
                }
            }
        }
    }

    private func resetSilenceTimer(token: UInt64, interval: TimeInterval) {
        silenceTimer?.invalidate()
        silenceTimer = Timer.scheduledTimer(withTimeInterval: interval, repeats: false) { [weak self] _ in
            guard let self = self, self.sessionToken == token, self.mode == .activeListening else { return }
            self.tapLock.lock()
            let lastVoice = self.tapLastVoiceAt
            self.tapLock.unlock()
            if !self.silenceExtendedOnce && (CFAbsoluteTimeGetCurrent() - lastVoice) < 0.28 {
                self.silenceExtendedOnce = true
                self.resetSilenceTimer(token: token, interval: 0.42)
                return
            }
            let cmd = self.lastCapturedText.trimmingCharacters(in: .whitespacesAndNewlines)
            self.teardownPipeline()
            self.setMode(.idle)
            if !cmd.isEmpty {
                self.onFinalCommand?(cmd)
            } else {
                self.onListeningTimeout?()
            }
        }
    }

    private func backoffDelay() -> TimeInterval {
        consecutiveErrors = min(consecutiveErrors + 1, 6)
        return min(8.0, 0.45 * pow(1.6, Double(consecutiveErrors - 1)))
    }

    private func scheduleRestart(targetMode: SpeechMode, delay: TimeInterval) {
        teardownPipeline()
        guard targetMode == .wakeStandby, !suspendedForTTS, !suspendedForSleep else {
            setMode(.idle)
            return
        }
        let item = DispatchWorkItem { [weak self] in
            guard let self = self, !self.suspendedForTTS, !self.suspendedForSleep else { return }
            if let allow = self.shouldResumeWakeStandby, !allow() { return }
            self.beginSession(mode: .wakeStandby, initialText: "")
        }
        retryWorkItem = item
        DispatchQueue.main.asyncAfter(deadline: .now() + delay, execute: item)
    }

    @objc private func handleAudioConfigChange() {
        DispatchQueue.main.async { [weak self] in
            guard let self = self, !self.suspendedForTTS, !self.suspendedForSleep else { return }
            let prevMode = self.mode
            let prevText = self.lastCapturedText
            self.teardownPipeline()
            self.audioEngine.reset()
            if prevMode == .wakeStandby {
                self.scheduleRestart(targetMode: .wakeStandby, delay: 0.65)
            } else if prevMode == .activeListening {
                self.beginSession(mode: .activeListening, initialText: prevText)
            }
        }
    }

    @objc private func handleSystemWillSleep() {
        DispatchQueue.main.async { [weak self] in
            guard let self = self else { return }
            self.suspendedForSleep = true
            self.teardownPipeline()
            self.audioEngine.reset()
            self.setMode(.idle)
        }
    }

    @objc private func handleSystemDidWake() {
        DispatchQueue.main.async { [weak self] in
            guard let self = self else { return }
            self.suspendedForSleep = false
            self.audioEngine.reset()
            self.consecutiveErrors = 0
            guard !self.suspendedForTTS, self.mode == .idle else { return }
            if self.shouldResumeWakeStandby?() == true {
                self.scheduleRestart(targetMode: .wakeStandby, delay: 1.5)
            }
        }
    }

    private static func computeRMS(buffer: AVAudioPCMBuffer) -> CGFloat {
        guard let chData = buffer.floatChannelData?[0] else { return 0 }
        let frameLen = Int(buffer.frameLength)
        guard frameLen > 0 else { return 0 }
        var sum: Float = 0
        for i in stride(from: 0, to: frameLen, by: 4) {
            let s = chData[i]
            sum += s * s
        }
        let rms = sqrt(sum / Float(max(1, frameLen / 4)))
        let scaled = min(1.0, max(0.0, CGFloat(rms * 9.5)))
        return scaled
    }
}

// MARK: - Router Process Bridge (ada_router.py)

struct AdaContactCandidateCard {
    let index: Int
    let name: String
    let subtitle: String
    let avatarPath: String
    let avatarData: String
    let initials: String

    static func fromJSON(_ dict: [String: Any]) -> AdaContactCandidateCard? {
        let name = (dict["name"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        guard !name.isEmpty else { return nil }
        return AdaContactCandidateCard(
            index: (dict["index"] as? Int) ?? 1,
            name: name,
            subtitle: (dict["subtitle"] as? String) ?? "",
            avatarPath: (dict["avatar_path"] as? String) ?? "",
            avatarData: (dict["avatar_data"] as? String) ?? "",
            initials: (dict["initials"] as? String) ?? "?"
        )
    }
}

struct AdaContactCard {
    let kind: String          // "message" | "call" | "disambig"
    let channel: String       // "WhatsApp", "WhatsApp Voz", "WhatsApp Video", "FaceTime", "Teléfono"
    let name: String
    let subtitle: String      // formatted phone
    let preview: String       // message text preview
    let avatarPath: String
    let avatarData: String
    let initials: String
    let confirmable: Bool
    let candidates: [AdaContactCandidateCard]

    static func fromJSON(_ raw: Any?) -> AdaContactCard? {
        guard let dict = raw as? [String: Any] else { return nil }
        let kind = (dict["kind"] as? String) ?? ""
        let name = (dict["name"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        guard !kind.isEmpty, !name.isEmpty else { return nil }
        let rawCands = (dict["candidates"] as? [[String: Any]]) ?? []
        let cands = rawCands.compactMap { AdaContactCandidateCard.fromJSON($0) }
        return AdaContactCard(
            kind: kind,
            channel: (dict["channel"] as? String) ?? "WhatsApp",
            name: name,
            subtitle: (dict["subtitle"] as? String) ?? "",
            preview: (dict["preview"] as? String) ?? "",
            avatarPath: (dict["avatar_path"] as? String) ?? "",
            avatarData: (dict["avatar_data"] as? String) ?? "",
            initials: (dict["initials"] as? String) ?? "?",
            confirmable: (dict["confirmable"] as? Bool) ?? false,
            candidates: cands
        )
    }
}

private func loadContactImage(path: String, dataURI: String) -> NSImage? {
    if !path.isEmpty, FileManager.default.isReadableFile(atPath: path), let img = NSImage(contentsOfFile: path) {
        return img
    }
    if let range = dataURI.range(of: "base64,") {
        let b64 = String(dataURI[range.upperBound...])
        if let data = Data(base64Encoded: b64, options: .ignoreUnknownCharacters), let img = NSImage(data: data) {
            return img
        }
    }
    return nil
}

struct AdaRouterResponse {
    let ok: Bool
    let tier: Int
    let model: String
    let displayText: String
    let spokenText: String
    let elapsedSeconds: Double
    let conversationID: String?
    let contactCard: AdaContactCard?

    init(
        ok: Bool,
        tier: Int,
        model: String,
        displayText: String,
        spokenText: String,
        elapsedSeconds: Double,
        conversationID: String?,
        contactCard: AdaContactCard? = nil
    ) {
        self.ok = ok
        self.tier = tier
        self.model = model
        self.displayText = displayText
        self.spokenText = spokenText
        self.elapsedSeconds = elapsedSeconds
        self.conversationID = conversationID
        self.contactCard = contactCard
    }
}

final class AdaRouterClient {
    private let queue = DispatchQueue(label: "com.sequoia.ada.router", qos: .userInitiated)
    private let lock = NSLock()
    private var workerProcess: Process?
    private var workerStdin: FileHandle?
    private var workerStdout: FileHandle?
    private var workerBuffer = Data()
    private var isShuttingDown = false

    private var nextRequestID = 1
    private var activeRequestID = 0
    private var activeOnDelta: ((String) -> Void)?
    private var activeOnStatus: ((String) -> Void)?
    private var activeCompletion: ((AdaRouterResponse) -> Void)?
    var onNotify: ((String, String, String, String?, String?) -> Void)?

    private var routerScriptPath: String {
        (NSHomeDirectory() as NSString).appendingPathComponent("Scripts/ada/ada_router.py")
    }

    func startWorker() {
        queue.async { [weak self] in
            guard let self = self else { return }
            self.lock.lock()
            self.isShuttingDown = false
            self.ensureWorkerLocked()
            self.lock.unlock()
        }
    }

    func shutdown() {
        lock.lock()
        isShuttingDown = true
        activeRequestID = 0
        activeOnDelta = nil
        activeOnStatus = nil
        activeCompletion = nil
        killWorkerLocked()
        lock.unlock()
    }

    func cancelActive() {
        lock.lock()
        let hadActive = (activeRequestID != 0)
        activeRequestID = 0
        activeOnDelta = nil
        activeOnStatus = nil
        activeCompletion = nil
        if hadActive {
            killWorkerLocked()
        }
        lock.unlock()

        if hadActive {
            queue.async { [weak self] in
                guard let self = self else { return }
                self.lock.lock()
                if !self.isShuttingDown {
                    self.ensureWorkerLocked()
                }
                self.lock.unlock()
            }
        }
    }

    private func killWorkerLocked() {
        let proc = workerProcess
        let out = workerStdout
        let inp = workerStdin
        workerProcess = nil
        workerStdout = nil
        workerStdin = nil
        workerBuffer.removeAll(keepingCapacity: false)

        out?.readabilityHandler = nil
        try? inp?.close()
        if let p = proc, p.isRunning {
            p.terminate()
        }
    }

    private func ensureWorkerLocked() {
        if let p = workerProcess, p.isRunning {
            return
        }
        killWorkerLocked()
        guard !isShuttingDown else { return }

        let rustBin = (NSHomeDirectory() as NSString).appendingPathComponent("Scripts/bin/sequoia-ada")
        let proc = Process()
        if FileManager.default.isExecutableFile(atPath: rustBin) {
            proc.executableURL = URL(fileURLWithPath: rustBin)
            proc.arguments = ["--worker"]
        } else {
            proc.executableURL = URL(fileURLWithPath: "/usr/bin/python3")
            proc.arguments = [routerScriptPath, "--worker"]
        }

        var env = ProcessInfo.processInfo.environment
        let extra = "/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:\(NSHomeDirectory())/.local/bin"
        env["PATH"] = extra + ":" + (env["PATH"] ?? "")
        proc.environment = env

        let inPipe = Pipe()
        let outPipe = Pipe()
        proc.standardInput = inPipe
        proc.standardOutput = outPipe
        proc.standardError = FileHandle.nullDevice

        do {
            try proc.run()
        } catch {
            adaLog("No pude iniciar ada_router.py --worker: \(error.localizedDescription)")
            return
        }

        let outHandle = outPipe.fileHandleForReading
        workerProcess = proc
        workerStdin = inPipe.fileHandleForWriting
        workerStdout = outHandle

        outHandle.readabilityHandler = { [weak self, weak proc] handle in
            let chunk = handle.availableData
            guard let self = self, let proc = proc else { return }
            self.handleWorkerChunk(chunk, from: proc)
        }
    }

    private func handleWorkerChunk(_ chunk: Data, from proc: Process) {
        if chunk.isEmpty {
            var failCB: ((AdaRouterResponse) -> Void)?
            lock.lock()
            guard workerProcess === proc else {
                lock.unlock()
                return
            }
            failCB = activeCompletion
            activeRequestID = 0
            activeOnDelta = nil
            activeOnStatus = nil
            activeCompletion = nil
            killWorkerLocked()
            let shouldRespawn = !isShuttingDown
            lock.unlock()

            if let cb = failCB {
                DispatchQueue.main.async {
                    cb(AdaRouterResponse(
                        ok: false,
                        tier: 1,
                        model: "error",
                        displayText: "La sesión rápida de Ada se reinició. Intenta de nuevo.",
                        spokenText: "La sesión de Ada se reinició. Intenta de nuevo.",
                        elapsedSeconds: 0.0,
                        conversationID: nil
                    ))
                }
            }
            if shouldRespawn {
                queue.asyncAfter(deadline: .now() + 0.4) { [weak self] in
                    guard let self = self else { return }
                    self.lock.lock()
                    if !self.isShuttingDown {
                        self.ensureWorkerLocked()
                    }
                    self.lock.unlock()
                }
            }
            return
        }

        var eventsToDispatch: [(type: String, id: Int, text: String, resp: AdaRouterResponse?)] = []
        var reqCallbacks: (delta: ((String) -> Void)?, status: ((String) -> Void)?, completion: ((AdaRouterResponse) -> Void)?) = (nil, nil, nil)

        lock.lock()
        guard workerProcess === proc else {
            lock.unlock()
            return
        }
        workerBuffer.append(chunk)

        while let nlRange = workerBuffer.range(of: Data([0x0A])) {
            let lineData = workerBuffer.subdata(in: workerBuffer.startIndex..<nlRange.lowerBound)
            workerBuffer.removeSubrange(workerBuffer.startIndex..<nlRange.upperBound)
            guard !lineData.isEmpty,
                  let obj = try? JSONSerialization.jsonObject(with: lineData) as? [String: Any],
                  let ev = obj["event"] as? String else {
                continue
            }
            if ev == "ready" || ev == "pong" {
                continue
            }
            if ev == "notify" {
                let nTitle = (obj["title"] as? String) ?? "Ada"
                let nSub = (obj["subtitle"] as? String) ?? ""
                let nBody = (obj["body"] as? String) ?? ""
                let nURL = (obj["url"] as? String).flatMap { $0.isEmpty ? nil : $0 }
                let nSpeak = (obj["speak"] as? String).flatMap { $0.isEmpty ? nil : $0 }
                let notifyCB = self.onNotify
                DispatchQueue.main.async {
                    notifyCB?(nTitle, nSub, nBody, nURL, nSpeak)
                }
                continue
            }
            let rid = (obj["id"] as? Int) ?? 0
            guard rid == activeRequestID && rid != 0 else {
                continue
            }
            if ev == "delta" {
                eventsToDispatch.append(("delta", rid, (obj["text"] as? String) ?? "", nil))
            } else if ev == "status" {
                eventsToDispatch.append(("status", rid, (obj["text"] as? String) ?? "", nil))
            } else if ev == "result" {
                let parsed = AdaRouterResponse(
                    ok: (obj["ok"] as? Bool) ?? false,
                    tier: (obj["tier"] as? Int) ?? 1,
                    model: (obj["model"] as? String) ?? "unknown",
                    displayText: (obj["display_text"] as? String) ?? "Listo.",
                    spokenText: (obj["spoken_text"] as? String) ?? "",
                    elapsedSeconds: (obj["elapsed_seconds"] as? Double) ?? 0.0,
                    conversationID: obj["conversation_id"] as? String,
                    contactCard: AdaContactCard.fromJSON(obj["contact_card"])
                )
                eventsToDispatch.append(("result", rid, "", parsed))
                reqCallbacks = (activeOnDelta, activeOnStatus, activeCompletion)
                activeRequestID = 0
                activeOnDelta = nil
                activeOnStatus = nil
                activeCompletion = nil
            }
        }
        if reqCallbacks.delta == nil && reqCallbacks.status == nil && reqCallbacks.completion == nil {
            reqCallbacks = (activeOnDelta, activeOnStatus, nil)
        }
        lock.unlock()

        for item in eventsToDispatch {
            DispatchQueue.main.async {
                switch item.type {
                case "delta":
                    reqCallbacks.delta?(item.text)
                case "status":
                    reqCallbacks.status?(item.text)
                case "result":
                    if let resp = item.resp {
                        reqCallbacks.completion?(resp)
                    }
                default:
                    break
                }
            }
        }
    }

    func send(
        query: String,
        deep: Bool = false,
        escalate: Bool = false,
        newSession: Bool = false,
        onDelta: ((String) -> Void)? = nil,
        onStatus: ((String) -> Void)? = nil,
        completion: @escaping (AdaRouterResponse) -> Void
    ) {
        queue.async { [weak self] in
            guard let self = self else { return }
            self.lock.lock()
            let hadActive = (self.activeRequestID != 0)
            if hadActive {
                self.activeRequestID = 0
                self.activeOnDelta = nil
                self.activeOnStatus = nil
                self.activeCompletion = nil
                self.killWorkerLocked()
            }
            self.isShuttingDown = false
            self.ensureWorkerLocked()

            guard let stdin = self.workerStdin else {
                self.lock.unlock()
                DispatchQueue.main.async {
                    completion(AdaRouterResponse(
                        ok: false,
                        tier: 0,
                        model: "error",
                        displayText: "No pude iniciar el worker de Ada.",
                        spokenText: "No pude iniciar el enrutador de Ada.",
                        elapsedSeconds: 0,
                        conversationID: nil
                    ))
                }
                return
            }

            let rid = self.nextRequestID
            self.nextRequestID &+= 1
            self.activeRequestID = rid
            self.activeOnDelta = onDelta
            self.activeOnStatus = onStatus
            self.activeCompletion = completion

            let payload: [String: Any] = [
                "id": rid,
                "query": query,
                "deep": deep,
                "escalate": escalate,
                "new_session": newSession
            ]
            guard let jsonData = try? JSONSerialization.data(withJSONObject: payload) else {
                self.activeRequestID = 0
                self.activeOnDelta = nil
                self.activeOnStatus = nil
                self.activeCompletion = nil
                self.lock.unlock()
                return
            }
            var line = jsonData
            line.append(0x0A)
            do {
                try stdin.write(contentsOf: line)
                self.lock.unlock()
            } catch {
                self.activeRequestID = 0
                self.activeOnDelta = nil
                self.activeOnStatus = nil
                self.activeCompletion = nil
                self.killWorkerLocked()
                self.lock.unlock()
                DispatchQueue.main.async {
                    completion(AdaRouterResponse(
                        ok: false,
                        tier: 1,
                        model: "error",
                        displayText: "Error al enviar la consulta a Ada: \(error.localizedDescription)",
                        spokenText: "Hubo un error al enviar tu consulta.",
                        elapsedSeconds: 0,
                        conversationID: nil
                    ))
                }
            }
        }
    }
}

// MARK: - Custom Views (Liquid Glass Pill, Animated Waveform, Keyable Panel)

final class KeyablePanel: NSPanel {
    override var canBecomeKey: Bool { true }
    override var canBecomeMain: Bool { true }
}

final class AdaTextField: NSTextField {
    var onCmdEnter: (() -> Void)?
    var onF5: (() -> Void)?

    override func performKeyEquivalent(with event: NSEvent) -> Bool {
        if event.keyCode == 96 || event.keyCode == 176 { // F5 / Apple Dictation key
            onF5?()
            return true
        }
        if event.modifierFlags.contains(.command) {
            if event.keyCode == 36 || event.keyCode == 76 { // Cmd+Return
                onCmdEnter?()
                return true
            }
            if let chars = event.charactersIgnoringModifiers?.lowercased() {
                switch chars {
                case "v": return NSApp.sendAction(#selector(NSText.paste(_:)), to: nil, from: self)
                case "c": return NSApp.sendAction(#selector(NSText.copy(_:)), to: nil, from: self)
                case "x": return NSApp.sendAction(#selector(NSText.cut(_:)), to: nil, from: self)
                case "a": return NSApp.sendAction(#selector(NSText.selectAll(_:)), to: nil, from: self)
                case "z": return NSApp.sendAction(Selector(("undo:")), to: nil, from: self)
                default: break
                }
            }
        }
        return super.performKeyEquivalent(with: event)
    }
}

enum WaveformState {
    case idle
    case listening
    case thinking
    case speaking
}

final class HoverTrackingVisualEffectView: NSVisualEffectView {
    var onHoverChanged: ((Bool) -> Void)?
    private var hoverArea: NSTrackingArea?

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let old = hoverArea {
            removeTrackingArea(old)
        }
        let area = NSTrackingArea(
            rect: bounds,
            options: [.mouseEnteredAndExited, .activeAlways, .inVisibleRect],
            owner: self,
            userInfo: nil
        )
        addTrackingArea(area)
        hoverArea = area
    }

    override func mouseEntered(with event: NSEvent) {
        super.mouseEntered(with: event)
        onHoverChanged?(true)
    }

    override func mouseExited(with event: NSEvent) {
        super.mouseExited(with: event)
        onHoverChanged?(false)
    }
}

final class AdaOrbView: NSView {
    private let haloLayer = CALayer()
    private let ringContainer = CALayer()
    private let ringGradient = CAGradientLayer()
    private let ringMask = CAShapeLayer()
    private let idleDot = CALayer()
    private var bars: [CALayer] = []
    private var animTimer: Timer?
    private var phase: CGFloat = 0
    private var liveLevel: CGFloat = 0

    var barColor: NSColor = .labelColor {
        didSet { updateColors() }
    }
    var deepMode: Bool = false {
        didSet {
            if oldValue != deepMode { updateAppearance() }
        }
    }
    var wakeEnabled: Bool = true {
        didSet {
            if oldValue != wakeEnabled { updateAppearance() }
        }
    }
    var state: WaveformState = .idle {
        didSet {
            if oldValue != state { updateAnimationState() }
        }
    }

    override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        wantsLayer = true
        layer?.masksToBounds = false

        haloLayer.masksToBounds = false
        layer?.addSublayer(haloLayer)

        ringContainer.masksToBounds = false
        ringGradient.startPoint = CGPoint(x: 0.0, y: 0.0)
        ringGradient.endPoint = CGPoint(x: 1.0, y: 1.0)
        ringMask.fillColor = nil
        ringMask.strokeColor = NSColor.white.cgColor
        ringMask.lineWidth = 2.0
        ringGradient.mask = ringMask
        ringContainer.addSublayer(ringGradient)
        layer?.addSublayer(ringContainer)

        idleDot.cornerRadius = 2.2
        layer?.addSublayer(idleDot)

        for _ in 0..<4 {
            let l = CALayer()
            l.cornerRadius = 1.15
            layer?.addSublayer(l)
            bars.append(l)
        }
        updateGeometry()
        updateAppearance()
        layoutBars(heights: [0.30, 0.56, 0.42, 0.26])
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }

    func setLiveLevel(_ level: CGFloat) {
        liveLevel = liveLevel * 0.42 + level * 0.58
    }

    private func updateColors() {
        updateAppearance()
    }

    private func updateAppearance() {
        let emerald = AdaTheme.colorFromHex("#34d399", fallback: .systemGreen)
        let emeraldDeep = AdaTheme.colorFromHex("#10b981", fallback: .systemGreen)
        let violet = AdaTheme.colorFromHex("#8b5cf6", fallback: .systemPurple)
        let cyan = AdaTheme.colorFromHex("#22d3ee", fallback: .systemTeal)
        let amber = AdaTheme.colorFromHex("#f59e0b", fallback: .systemOrange)
        let amberLight = AdaTheme.colorFromHex("#fbbf24", fallback: .systemYellow)
        let softWhite = AdaTheme.colorFromHex("#f4f5f8", fallback: .white)

        CATransaction.begin()
        CATransaction.setDisableActions(true)
        switch state {
        case .idle:
            ringGradient.colors = [
                NSColor.white.withAlphaComponent(0.24).cgColor,
                NSColor.white.withAlphaComponent(0.10).cgColor
            ]
            haloLayer.shadowColor = wakeEnabled ? emerald.cgColor : NSColor.clear.cgColor
            haloLayer.shadowRadius = wakeEnabled ? 5.0 : 0.0
            haloLayer.shadowOpacity = wakeEnabled ? 0.30 : 0.0
            idleDot.isHidden = false
            idleDot.backgroundColor = (wakeEnabled ? emerald : NSColor.white.withAlphaComponent(0.32)).cgColor
            for (idx, bar) in bars.enumerated() {
                bar.opacity = 0.0
                bar.backgroundColor = barColor.withAlphaComponent(idx == 1 || idx == 2 ? 0.85 : 0.50).cgColor
            }
            ringContainer.removeAnimation(forKey: "spin")
        case .listening:
            ringGradient.colors = [emerald.cgColor, emeraldDeep.cgColor]
            haloLayer.shadowColor = emerald.cgColor
            haloLayer.shadowRadius = 7.0
            haloLayer.shadowOpacity = 0.55
            idleDot.isHidden = true
            for (idx, bar) in bars.enumerated() {
                bar.opacity = 1.0
                bar.backgroundColor = emerald.withAlphaComponent(idx == 1 || idx == 2 ? 0.96 : 0.72).cgColor
            }
            ringContainer.removeAnimation(forKey: "spin")
        case .thinking:
            let c1 = deepMode ? amber : violet
            let c2 = deepMode ? amberLight : cyan
            ringGradient.colors = [c1.cgColor, c2.cgColor]
            haloLayer.shadowColor = c1.cgColor
            haloLayer.shadowRadius = 8.0
            haloLayer.shadowOpacity = 0.55
            idleDot.isHidden = false
            idleDot.backgroundColor = c2.cgColor
            for bar in bars { bar.opacity = 0.0 }
            if ringContainer.animation(forKey: "spin") == nil {
                let spin = CABasicAnimation(keyPath: "transform.rotation.z")
                spin.fromValue = 0
                spin.toValue = -Double.pi * 2.0
                spin.duration = 1.15
                spin.repeatCount = .infinity
                spin.isRemovedOnCompletion = false
                ringContainer.add(spin, forKey: "spin")
            }
        case .speaking:
            ringGradient.colors = [softWhite.cgColor, emerald.cgColor]
            haloLayer.shadowColor = emerald.cgColor
            haloLayer.shadowRadius = 6.5
            haloLayer.shadowOpacity = 0.42
            idleDot.isHidden = true
            for (idx, bar) in bars.enumerated() {
                bar.opacity = 1.0
                bar.backgroundColor = (idx == 1 || idx == 2 ? softWhite : emerald).withAlphaComponent(0.90).cgColor
            }
            ringContainer.removeAnimation(forKey: "spin")
        }
        CATransaction.commit()
    }

    private func updateAnimationState() {
        animTimer?.invalidate()
        animTimer = nil
        updateAppearance()
        if state == .idle {
            haloLayer.transform = CATransform3DIdentity
            return
        }
        animTimer = Timer.scheduledTimer(withTimeInterval: 1.0 / 30.0, repeats: true) { [weak self] _ in
            self?.tick()
        }
    }

    private func tick() {
        phase += 0.21
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        switch state {
        case .listening:
            let base = max(0.22, min(1.0, liveLevel))
            let scale = 1.0 + base * 0.14
            haloLayer.transform = CATransform3DMakeScale(scale, scale, 1.0)
            haloLayer.shadowOpacity = Float(0.38 + base * 0.42)
            let weights: [CGFloat] = [0.64, 1.0, 0.86, 0.58]
            let heights = weights.enumerated().map { idx, w in
                max(0.22, min(1.0, base * w + 0.12 * sin(phase * 1.45 + CGFloat(idx) * 1.15)))
            }
            layoutBars(heights: heights)
        case .thinking:
            let pulse = 0.85 + 0.28 * sin(phase * 1.35)
            idleDot.transform = CATransform3DMakeScale(pulse, pulse, 1.0)
            haloLayer.shadowOpacity = Float(0.36 + 0.22 * (0.5 + 0.5 * sin(phase * 1.2)))
        case .speaking:
            let pulse = 1.0 + 0.08 * abs(sin(phase * 0.9))
            haloLayer.transform = CATransform3DMakeScale(pulse, pulse, 1.0)
            let heights = (0..<bars.count).map { idx in
                0.28 + 0.62 * abs(sin(phase * 1.25 + CGFloat(idx) * 0.88))
            }
            layoutBars(heights: heights)
        case .idle:
            break
        }
        CATransaction.commit()
    }

    private func updateGeometry() {
        let w = bounds.width
        let h = bounds.height
        let side = min(w, h)
        let center = CGPoint(x: w / 2.0, y: h / 2.0)

        haloLayer.frame = bounds
        haloLayer.shadowPath = CGPath(ellipseIn: bounds.insetBy(dx: 2, dy: 2), transform: nil)

        ringContainer.frame = bounds
        ringGradient.frame = bounds
        let inset: CGFloat = 2.0
        let ringRect = CGRect(x: center.x - side / 2.0 + inset, y: center.y - side / 2.0 + inset, width: max(2, side - inset * 2), height: max(2, side - inset * 2))
        ringMask.path = CGPath(ellipseIn: ringRect, transform: nil)

        let dotS: CGFloat = 5.0
        idleDot.frame = CGRect(x: center.x - dotS / 2.0, y: center.y - dotS / 2.0, width: dotS, height: dotS)
        idleDot.cornerRadius = dotS / 2.0
    }

    private func layoutBars(heights: [CGFloat]) {
        let w = bounds.width
        let h = bounds.height
        let barW: CGFloat = 2.1
        let gap: CGFloat = 1.9
        let totalW = CGFloat(bars.count) * barW + CGFloat(bars.count - 1) * gap
        let startX = (w - totalW) / 2.0
        let maxBarH = max(6.0, min(w, h) - 12.0)
        for (idx, bar) in bars.enumerated() {
            let frac = idx < heights.count ? heights[idx] : 0.4
            let bh = max(3.0, maxBarH * frac)
            bar.frame = CGRect(x: startX + CGFloat(idx) * (barW + gap), y: (h - bh) / 2.0, width: barW, height: bh)
        }
    }

    override func layout() {
        super.layout()
        updateGeometry()
        if state == .idle {
            layoutBars(heights: [0.30, 0.56, 0.42, 0.26])
        }
    }
}

// MARK: - Contact Verification Card (Call / Message / Disambiguation)

final class AdaContactCardView: NSView {
    var onAction: ((String) -> Void)?
    private(set) var preferredHeight: CGFloat = 0
    private var card: AdaContactCard?
    private var currentTheme = AdaTheme.load()

    override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        wantsLayer = true
        layer?.cornerRadius = 12
        layer?.masksToBounds = true
        layer?.borderWidth = 0.75
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) not supported")
    }

    func applyTheme(_ theme: AdaTheme) {
        currentTheme = theme
        if let c = card {
            configure(with: c, theme: theme)
        }
    }

    func configure(with newCard: AdaContactCard?, theme: AdaTheme) {
        currentTheme = theme
        card = newCard
        subviews.forEach { $0.removeFromSuperview() }

        guard let c = newCard else {
            preferredHeight = 0
            isHidden = true
            return
        }

        isHidden = false
        layer?.backgroundColor = (theme.isDark
            ? NSColor.white.withAlphaComponent(0.065)
            : theme.fg.withAlphaComponent(0.055)).cgColor
        layer?.borderColor = (theme.isDark
            ? NSColor.white.withAlphaComponent(0.13)
            : theme.fg.withAlphaComponent(0.12)).cgColor

        if c.kind == "disambig", !c.candidates.isEmpty {
            let shown = Array(c.candidates.prefix(4))
            preferredHeight = min(178, 28 + CGFloat(shown.count) * 38)
            rebuildDisambigLayout(card: c, candidates: shown, theme: theme)
        } else {
            preferredHeight = c.preview.isEmpty ? 64 : 84
            rebuildSingleLayout(card: c, theme: theme)
        }
    }

    override func layout() {
        super.layout()
        guard let c = card else { return }
        subviews.forEach { $0.removeFromSuperview() }
        if c.kind == "disambig", !c.candidates.isEmpty {
            rebuildDisambigLayout(card: c, candidates: Array(c.candidates.prefix(4)), theme: currentTheme)
        } else {
            rebuildSingleLayout(card: c, theme: currentTheme)
        }
    }

    private func makeAvatarView(size: CGFloat, path: String, dataURI: String, initials: String, theme: AdaTheme) -> NSView {
        let box = NSView(frame: NSRect(x: 0, y: 0, width: size, height: size))
        box.wantsLayer = true
        box.layer?.cornerRadius = size / 2
        box.layer?.masksToBounds = true
        box.layer?.borderWidth = 1.0
        box.layer?.borderColor = (theme.isDark
            ? NSColor.white.withAlphaComponent(0.20)
            : theme.fg.withAlphaComponent(0.15)).cgColor

        if let img = loadContactImage(path: path, dataURI: dataURI) {
            let iv = NSImageView(frame: box.bounds)
            iv.image = img
            iv.imageScaling = .scaleProportionallyUpOrDown
            iv.imageAlignment = .alignCenter
            iv.wantsLayer = true
            iv.layer?.contentsGravity = .resizeAspectFill
            box.addSubview(iv)
        } else {
            box.layer?.backgroundColor = theme.liveDot.withAlphaComponent(theme.isDark ? 0.22 : 0.16).cgColor
            let lbl = NSTextField(labelWithString: initials)
            lbl.alignment = .center
            lbl.font = NSFont.systemFont(ofSize: size >= 40 ? 15 : 11, weight: .bold)
            lbl.textColor = theme.fg.withAlphaComponent(0.92)
            let lh: CGFloat = size >= 40 ? 20 : 14
            lbl.frame = NSRect(x: 0, y: (size - lh) / 2, width: size, height: lh)
            box.addSubview(lbl)
        }
        return box
    }

    private func channelColors(for channel: String, theme: AdaTheme) -> (bg: NSColor, fg: NSColor, border: NSColor) {
        let low = channel.lowercased()
        if low.contains("whatsapp") {
            let green = AdaTheme.colorFromHex(theme.isDark ? "#34d399" : "#059669", fallback: theme.liveDot)
            return (green.withAlphaComponent(0.16), green, green.withAlphaComponent(0.38))
        }
        let blue = AdaTheme.colorFromHex(theme.isDark ? "#60a5fa" : "#2563eb", fallback: theme.accent)
        return (blue.withAlphaComponent(0.16), blue, blue.withAlphaComponent(0.38))
    }

    private func makePillBadge(text: String, theme: AdaTheme) -> NSView {
        let colors = channelColors(for: text, theme: theme)
        let font = NSFont.systemFont(ofSize: 9.5, weight: .semibold)
        let tw = ceil((text as NSString).size(withAttributes: [.font: font]).width)
        let w = tw + 12
        let h: CGFloat = 17
        let wrap = NSView(frame: NSRect(x: 0, y: 0, width: w, height: h))
        wrap.wantsLayer = true
        wrap.layer?.cornerRadius = h / 2
        wrap.layer?.backgroundColor = colors.bg.cgColor
        wrap.layer?.borderWidth = 0.75
        wrap.layer?.borderColor = colors.border.cgColor
        let lbl = NSTextField(labelWithString: text)
        lbl.font = font
        lbl.textColor = colors.fg
        lbl.alignment = .center
        lbl.frame = NSRect(x: 0, y: 2, width: w, height: 13)
        wrap.addSubview(lbl)
        return wrap
    }

    private func makeActionButton(title: String, primary: Bool, tag: Int, action: Selector, frame: NSRect, theme: AdaTheme) -> NSButton {
        let btn = NSButton(frame: frame)
        btn.title = title
        btn.tag = tag
        btn.isBordered = false
        btn.wantsLayer = true
        btn.layer?.cornerRadius = 7
        btn.layer?.borderWidth = 0.75
        btn.target = self
        btn.action = action
        let font = NSFont.systemFont(ofSize: 10.5, weight: primary ? .semibold : .medium)
        if primary {
            let green = AdaTheme.colorFromHex(theme.isDark ? "#34d399" : "#059669", fallback: theme.liveDot)
            btn.layer?.backgroundColor = green.withAlphaComponent(theme.isDark ? 0.22 : 0.16).cgColor
            btn.layer?.borderColor = green.withAlphaComponent(0.50).cgColor
            btn.attributedTitle = NSAttributedString(string: title, attributes: [.foregroundColor: green, .font: font])
        } else {
            btn.layer?.backgroundColor = (theme.isDark ? NSColor.white.withAlphaComponent(0.08) : theme.fg.withAlphaComponent(0.07)).cgColor
            btn.layer?.borderColor = (theme.isDark ? NSColor.white.withAlphaComponent(0.14) : theme.fg.withAlphaComponent(0.12)).cgColor
            btn.attributedTitle = NSAttributedString(string: title, attributes: [.foregroundColor: theme.fg.withAlphaComponent(0.84), .font: font])
        }
        return btn
    }

    private func rebuildSingleLayout(card c: AdaContactCard, theme: AdaTheme) {
        let w = bounds.width > 0 ? bounds.width : 504
        let h = bounds.height > 0 ? bounds.height : preferredHeight

        let avSize: CGFloat = 44
        let av = makeAvatarView(size: avSize, path: c.avatarPath, dataURI: c.avatarData, initials: c.initials, theme: theme)
        av.frame.origin = NSPoint(x: 12, y: (h - avSize) / 2)
        addSubview(av)

        let btnW: CGFloat = 74
        let rightReserve: CGFloat = c.confirmable ? (btnW + 24) : 14
        let textX: CGFloat = 68
        let textMaxW = max(120, w - textX - rightReserve)

        let badge = makePillBadge(text: c.channel, theme: theme)
        let nameFont = NSFont.systemFont(ofSize: 13.5, weight: .semibold)
        let nameMaxW = max(60, textMaxW - badge.frame.width - 8)
        let rawNameW = ceil((c.name as NSString).size(withAttributes: [.font: nameFont]).width) + 2
        let actualNameW = min(nameMaxW, rawNameW)

        let hasSubtitle = !c.subtitle.isEmpty
        let hasPreview = !c.preview.isEmpty
        let nameY: CGFloat
        if hasPreview {
            nameY = h - 25
        } else if hasSubtitle {
            nameY = h - 29
        } else {
            nameY = (h - 19) / 2
        }

        let nameLbl = NSTextField(labelWithString: c.name)
        nameLbl.font = nameFont
        nameLbl.textColor = theme.fg.withAlphaComponent(0.96)
        nameLbl.lineBreakMode = .byTruncatingTail
        nameLbl.frame = NSRect(x: textX, y: nameY, width: actualNameW, height: 19)
        addSubview(nameLbl)

        badge.frame.origin = NSPoint(x: textX + actualNameW + 7, y: nameY + 1)
        addSubview(badge)

        if hasSubtitle {
            let subLbl = NSTextField(labelWithString: c.subtitle)
            subLbl.font = NSFont.monospacedDigitSystemFont(ofSize: 11, weight: .regular)
            subLbl.textColor = theme.muted
            subLbl.lineBreakMode = .byTruncatingTail
            subLbl.frame = NSRect(x: textX, y: nameY - 16, width: textMaxW, height: 14)
            addSubview(subLbl)
        }

        if hasPreview {
            let prevLbl = NSTextField(wrappingLabelWithString: "“\(c.preview)”")
            prevLbl.font = NSFont.systemFont(ofSize: 11.5, weight: .regular)
            prevLbl.textColor = theme.fg.withAlphaComponent(theme.isDark ? 0.84 : 0.88)
            prevLbl.maximumNumberOfLines = 2
            prevLbl.lineBreakMode = .byTruncatingTail
            let prevTop = hasSubtitle ? (nameY - 19) : (nameY - 4)
            let prevH = max(16, prevTop - 6)
            prevLbl.frame = NSRect(x: textX, y: 6, width: textMaxW, height: prevH)
            addSubview(prevLbl)
        }

        if c.confirmable {
            let bx = w - btnW - 12
            let cy = h / 2
            let confirmBtn = makeActionButton(title: "Confirmar", primary: true, tag: 0, action: #selector(confirmTapped), frame: NSRect(x: bx, y: cy + 3, width: btnW, height: 22), theme: theme)
            let cancelBtn = makeActionButton(title: "Cancelar", primary: false, tag: 0, action: #selector(cancelTapped), frame: NSRect(x: bx, y: cy - 25, width: btnW, height: 22), theme: theme)
            addSubview(confirmBtn)
            addSubview(cancelBtn)
        }
    }

    private func rebuildDisambigLayout(card c: AdaContactCard, candidates: [AdaContactCandidateCard], theme: AdaTheme) {
        let w = bounds.width > 0 ? bounds.width : 504
        let h = bounds.height > 0 ? bounds.height : preferredHeight

        let headerLbl = NSTextField(labelWithString: c.name)
        headerLbl.font = NSFont.systemFont(ofSize: 11.5, weight: .semibold)
        headerLbl.textColor = theme.muted
        headerLbl.frame = NSRect(x: 12, y: h - 22, width: 180, height: 15)
        addSubview(headerLbl)

        let badge = makePillBadge(text: c.channel, theme: theme)
        badge.frame.origin = NSPoint(x: w - badge.frame.width - 12, y: h - 23)
        addSubview(badge)

        var rowY = h - 26 - 34
        for cand in candidates {
            let av = makeAvatarView(size: 28, path: cand.avatarPath, dataURI: cand.avatarData, initials: cand.initials, theme: theme)
            av.frame.origin = NSPoint(x: 12, y: rowY + 3)
            addSubview(av)

            let title = "#\(cand.index)  \(cand.name)"
            let tLbl = NSTextField(labelWithString: title)
            tLbl.font = NSFont.systemFont(ofSize: 12.5, weight: .medium)
            tLbl.textColor = theme.fg.withAlphaComponent(0.95)
            tLbl.lineBreakMode = .byTruncatingTail
            tLbl.frame = NSRect(x: 48, y: cand.subtitle.isEmpty ? rowY + 9 : rowY + 15, width: max(100, w - 134), height: 16)
            addSubview(tLbl)

            if !cand.subtitle.isEmpty {
                let sLbl = NSTextField(labelWithString: cand.subtitle)
                sLbl.font = NSFont.monospacedDigitSystemFont(ofSize: 10.5, weight: .regular)
                sLbl.textColor = theme.muted
                sLbl.frame = NSRect(x: 48, y: rowY + 2, width: max(100, w - 134), height: 13)
                addSubview(sLbl)
            }

            let pickBtn = makeActionButton(title: "Elegir", primary: true, tag: cand.index, action: #selector(candidateTapped(_:)), frame: NSRect(x: w - 76, y: rowY + 6, width: 64, height: 22), theme: theme)
            addSubview(pickBtn)

            rowY -= 38
        }
    }

    @objc private func confirmTapped() {
        onAction?("sí")
    }

    @objc private func cancelTapped() {
        onAction?("cancela")
    }

    @objc private func candidateTapped(_ sender: NSButton) {
        onAction?("el \(sender.tag)")
    }
}

// MARK: - Clickable Sequoia Liquid Glass Toast Banner

final class AdaToastPanel: NSPanel {
    override var canBecomeKey: Bool { false }
    override var canBecomeMain: Bool { false }
}

final class AdaToastClickView: NSView {
    var onClick: (() -> Void)?
    override func mouseDown(with event: NSEvent) {
        onClick?()
    }
}

final class AdaToastManager {
    private var panel: AdaToastPanel?
    private var dismissWorkItem: DispatchWorkItem?
    private var activeURL: URL?

    func show(title: String, subtitle: String, body: String, urlString: String?) {
        dismissWorkItem?.cancel()
        dismissWorkItem = nil
        panel?.orderOut(nil)
        panel = nil

        if let raw = urlString, !raw.isEmpty, let u = URL(string: raw) {
            activeURL = u
        } else {
            activeURL = nil
        }

        let w: CGFloat = 348
        let h: CGFloat = 78
        let screen = NSScreen.main?.visibleFrame ?? NSRect(x: 0, y: 0, width: 1440, height: 900)
        let frame = NSRect(x: screen.maxX - w - 16, y: screen.maxY - h - 14, width: w, height: h)

        let p = AdaToastPanel(contentRect: frame, styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
        p.level = .floating
        p.isOpaque = false
        p.backgroundColor = .clear
        p.hasShadow = true
        p.hidesOnDeactivate = false
        p.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]

        let theme = AdaTheme.load()
        p.appearance = NSAppearance(named: theme.isDark ? .darkAqua : .aqua)

        let vfx = NSVisualEffectView(frame: NSRect(origin: .zero, size: frame.size))
        vfx.material = theme.isDark ? .hudWindow : .popover
        vfx.blendingMode = .behindWindow
        vfx.state = .active
        vfx.wantsLayer = true
        vfx.layer?.cornerRadius = 16
        vfx.layer?.masksToBounds = true
        vfx.layer?.borderWidth = 1.0
        vfx.layer?.borderColor = theme.liveDot.withAlphaComponent(0.42).cgColor

        let tint = NSView(frame: vfx.bounds)
        tint.wantsLayer = true
        tint.layer?.backgroundColor = (theme.isDark ? theme.bg.withAlphaComponent(0.76) : NSColor.white.withAlphaComponent(0.84)).cgColor
        vfx.addSubview(tint)

        let clickLayer = AdaToastClickView(frame: vfx.bounds)
        clickLayer.onClick = { [weak self] in
            if let u = self?.activeURL {
                NSWorkspace.shared.open(u)
            }
            self?.dismiss()
        }
        vfx.addSubview(clickLayer)

        let dot = NSView(frame: NSRect(x: 14, y: h - 22, width: 7, height: 7))
        dot.wantsLayer = true
        dot.layer?.cornerRadius = 3.5
        dot.layer?.backgroundColor = theme.liveDot.cgColor
        clickLayer.addSubview(dot)

        let titleLbl = NSTextField(labelWithString: title)
        titleLbl.font = NSFont.systemFont(ofSize: 12.5, weight: .semibold)
        titleLbl.textColor = theme.fg
        titleLbl.lineBreakMode = .byTruncatingTail
        titleLbl.frame = NSRect(x: 27, y: h - 27, width: w - 98, height: 17)
        clickLayer.addSubview(titleLbl)

        if !subtitle.isEmpty {
            let subLbl = NSTextField(labelWithString: subtitle)
            subLbl.font = NSFont.systemFont(ofSize: 10.5, weight: .medium)
            subLbl.textColor = theme.liveDot.withAlphaComponent(0.92)
            subLbl.lineBreakMode = .byTruncatingTail
            subLbl.frame = NSRect(x: 27, y: h - 42, width: w - 80, height: 14)
            clickLayer.addSubview(subLbl)
        }

        let bodyLbl = NSTextField(wrappingLabelWithString: body)
        bodyLbl.font = NSFont.systemFont(ofSize: 11.5, weight: .regular)
        bodyLbl.textColor = theme.fg.withAlphaComponent(0.86)
        bodyLbl.maximumNumberOfLines = 2
        bodyLbl.lineBreakMode = .byTruncatingTail
        let bodyY: CGFloat = subtitle.isEmpty ? 12 : 8
        let bodyH: CGFloat = subtitle.isEmpty ? 38 : 28
        bodyLbl.frame = NSRect(x: 27, y: bodyY, width: w - 42, height: bodyH)
        clickLayer.addSubview(bodyLbl)

        if activeURL != nil {
            let openLbl = NSTextField(labelWithString: "Abrir ↗")
            openLbl.font = NSFont.systemFont(ofSize: 10, weight: .semibold)
            openLbl.textColor = theme.muted
            openLbl.alignment = .right
            openLbl.frame = NSRect(x: w - 76, y: h - 25, width: 46, height: 14)
            clickLayer.addSubview(openLbl)
        }

        let closeBtn = NSButton(title: "×", target: self, action: #selector(closeTapped))
        closeBtn.isBordered = false
        closeBtn.font = NSFont.systemFont(ofSize: 14, weight: .medium)
        closeBtn.contentTintColor = theme.muted
        closeBtn.frame = NSRect(x: w - 26, y: h - 28, width: 20, height: 20)
        vfx.addSubview(closeBtn)

        p.contentView = vfx
        p.alphaValue = 0.0
        p.orderFrontRegardless()
        self.panel = p

        if let snd = NSSound(named: NSSound.Name("Glass")) {
            snd.volume = 0.22
            snd.play()
        }

        NSAnimationContext.runAnimationGroup { ctx in
            ctx.duration = 0.20
            ctx.timingFunction = CAMediaTimingFunction(name: .easeOut)
            p.animator().alphaValue = 1.0
        }

        let item = DispatchWorkItem { [weak self] in
            self?.dismiss()
        }
        dismissWorkItem = item
        DispatchQueue.main.asyncAfter(deadline: .now() + 6.5, execute: item)
    }

    @objc private func closeTapped() {
        dismiss()
    }

    func dismiss() {
        dismissWorkItem?.cancel()
        dismissWorkItem = nil
        guard let p = panel else { return }
        panel = nil
        NSAnimationContext.runAnimationGroup({ ctx in
            ctx.duration = 0.18
            ctx.timingFunction = CAMediaTimingFunction(name: .easeIn)
            p.animator().alphaValue = 0.0
        }, completionHandler: {
            p.orderOut(nil)
        })
    }
}

// MARK: - Main Overlay & Menu Bar Application Controller

final class AdaAppController: NSObject, NSApplicationDelegate, NSWindowDelegate, NSTextFieldDelegate, UNUserNotificationCenterDelegate {
    private let panel: KeyablePanel
    private let vfx: HoverTrackingVisualEffectView
    private let tintView = NSView()
    private let sheenLayer = CAGradientLayer()
    private let topHighlightLayer = CAGradientLayer()
    private let stateBorderLayer = CAGradientLayer()
    private let stateBorderMask = CAShapeLayer()
    private let waveform = AdaOrbView(frame: NSRect(x: 0, y: 0, width: 26, height: 26))
    private let textField = AdaTextField()
    private let voiceMenuButton = NSButton(title: "", target: nil, action: nil)
    private let deepButton = NSButton(title: "L2", target: nil, action: nil)
    private let wakeButton = NSButton(title: "Ada", target: nil, action: nil)

    private let divider = NSView()
    private let contactCardView = AdaContactCardView()
    private let scrollView = NSScrollView()
    private let responseTextView = NSTextView()
    private let metaPillView = NSView()
    private let metaDotView = NSView()
    private let metaLabel = NSTextField(labelWithString: "")
    private let escalateButton = NSButton(title: "Escalar L2", target: nil, action: nil)
    private let muteSpeakButton = NSButton(title: "Silenciar", target: nil, action: nil)
    private let copyButton = NSButton(title: "Copiar", target: nil, action: nil)
    private let resetButton = NSButton(title: "Nueva", target: nil, action: nil)
    private let settingsButton = NSButton(title: "Abrir Privacidad", target: nil, action: nil)

    private var statusItem: NSStatusItem?
    private var wakeMenuItem: NSMenuItem?
    private var deepMenuItem: NSMenuItem?
    private var ttsMenuItem: NSMenuItem?
    private var continuousMenuItem: NSMenuItem?
    private var voiceMenuItems: [NSMenuItem] = []
    private weak var speedValueLabel: NSTextField?
    private var localKeyMonitor: Any?

    private let speech = AdaSpeechEngine()
    private let speaker = AdaSpeaker()
    private let router = AdaRouterClient()
    private var sentenceChunker = AdaSentenceChunker()

    private var theme = AdaTheme.load()
    private let compactWidth: CGFloat = 468
    private let expandedWidth: CGFloat = 524
    private var currentWidth: CGFloat = 468
    private let baseHeight: CGFloat = 52
    private var anchorX: CGFloat = 0
    private var anchorTopY: CGFloat = 0
    private var isHovering = false
    private var notificationsAuthorized = false
    private let toastManager = AdaToastManager()

    private var isThinking = false
    private var deepArmed = false
    private var wakeWordEnabled: Bool = true
    private var continuousConversationEnabled: Bool = true
    private var inFollowUpListening = false
    private var suppressNextFollowUp = false
    private var followUpWorkItem: DispatchWorkItem?
    private var showPrivacyButton = false
    private var hasPermissionProblem = false
    private var dictationDisabled = false
    private var notifiedDictationDisabled = false
    private var isProgrammaticTextUpdate = false
    private var currentResponseText = ""
    private var currentContactCard: AdaContactCard?
    private var hasResponse = false

    private let startInBackground: Bool
    private let initialAction: String?

    init(startInBackground: Bool, initialAction: String?) {
        self.startInBackground = startInBackground
        self.initialAction = initialAction

        let screen = NSScreen.main?.visibleFrame ?? NSRect(x: 0, y: 0, width: 1440, height: 900)
        self.anchorX = screen.midX - (compactWidth / 2)
        self.anchorTopY = screen.maxY - 12

        let rect = NSRect(x: anchorX, y: anchorTopY - baseHeight, width: compactWidth, height: baseHeight)
        panel = KeyablePanel(contentRect: rect, styleMask: [.borderless], backing: .buffered, defer: false)
        vfx = HoverTrackingVisualEffectView(frame: NSRect(origin: .zero, size: rect.size))
        super.init()

        let defaults = UserDefaults.standard
        if defaults.object(forKey: kWakePrefKey) == nil {
            defaults.set(true, forKey: kWakePrefKey)
        }
        if defaults.object(forKey: kTTSPrefKey) == nil {
            defaults.set(true, forKey: kTTSPrefKey)
        }
        if defaults.string(forKey: kVoicePrefKey) == nil {
            defaults.set(kDefaultVoiceID, forKey: kVoicePrefKey)
        }
        if defaults.object(forKey: kSpeedPrefKey) == nil {
            defaults.set(kDefaultSpeechRate, forKey: kSpeedPrefKey)
        }
        if defaults.object(forKey: kContinuousConvKey) == nil {
            defaults.set(true, forKey: kContinuousConvKey)
        }
        wakeWordEnabled = defaults.bool(forKey: kWakePrefKey)
        continuousConversationEnabled = defaults.bool(forKey: kContinuousConvKey)
        speaker.enabled = defaults.bool(forKey: kTTSPrefKey)
        let savedVoice = defaults.string(forKey: kVoicePrefKey) ?? kDefaultVoiceID
        speaker.voiceID = kAdaVoiceOptions.contains(where: { $0.id == savedVoice }) ? savedVoice : kDefaultVoiceID
        let savedRate = defaults.double(forKey: kSpeedPrefKey)
        speaker.speechRate = (savedRate >= 0.80 && savedRate <= 1.60) ? savedRate : kDefaultSpeechRate

        configureWindow()
        configureCallbacks()
        applyTheme()
        layoutViews(height: baseHeight)
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        adaLog("Ada iniciado (background=\(startInBackground), wake=\(wakeWordEnabled), voice=\(speaker.voiceID), ax_trusted=\(AXIsProcessTrusted()), action=\(initialAction ?? "none"))")
        setupMenuBar()
        installEditMenu()

        localKeyMonitor = NSEvent.addLocalMonitorForEvents(matching: [.keyDown, .systemDefined]) { [weak self] event in
            if event.type == .keyDown && (event.keyCode == 96 || event.keyCode == 176) { // F5 / Dictation key
                self?.toggleMicAction()
                return nil
            }
            return event
        }
        let center = UNUserNotificationCenter.current()
        center.delegate = self
        center.requestAuthorization(options: [.alert, .sound]) { [weak self] granted, err in
            center.getNotificationSettings { settings in
                DispatchQueue.main.async {
                    self?.notificationsAuthorized = (settings.authorizationStatus == .authorized)
                    adaLog("notif_auth=\(settings.authorizationStatus.rawValue) granted=\(granted) err=\(err?.localizedDescription ?? "none")")
                }
            }
        }

        router.onNotify = { [weak self] title, subtitle, body, urlStr, speakText in
            self?.handleIncomingNotification(title: title, subtitle: subtitle, body: body, urlString: urlStr, speak: speakText)
        }
        router.startWorker()
        speaker.startWorker()

        DistributedNotificationCenter.default().addObserver(
            self,
            selector: #selector(handleDistributedCommand(_:)),
            name: kAdaCommandNotification,
            object: nil
        )

        if wakeWordEnabled {
            speech.startWakeStandby()
        }
        updateStatusIcon()

        if let action = initialAction {
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.08) {
                self.dispatchAction(action)
            }
        } else if !startInBackground {
            showOverlay(startVoice: true)
        }
    }

    func applicationWillTerminate(_ notification: Notification) {
        if let monitor = localKeyMonitor {
            NSEvent.removeMonitor(monitor)
            localKeyMonitor = nil
        }
        speech.stopAll()
        speaker.stop()
        speaker.shutdown()
        router.shutdown()
    }

    func userNotificationCenter(_ center: UNUserNotificationCenter, willPresent notification: UNNotification, withCompletionHandler completionHandler: @escaping (UNNotificationPresentationOptions) -> Void) {
        completionHandler([.banner, .sound])
    }

    func userNotificationCenter(_ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse, withCompletionHandler completionHandler: @escaping () -> Void) {
        if let rawURL = response.notification.request.content.userInfo["url"] as? String,
           let url = URL(string: rawURL) {
            NSWorkspace.shared.open(url)
        }
        completionHandler()
    }

    private func handleIncomingNotification(title: String, subtitle: String, body: String, urlString: String?, speak: String?) {
        adaLog("Notify recibido: title=\(title) sub=\(subtitle) url=\(urlString ?? "") speak_len=\(speak?.count ?? 0)")

        UNUserNotificationCenter.current().getNotificationSettings { [weak self] settings in
            DispatchQueue.main.async {
                guard let self = self else { return }
                if settings.authorizationStatus == .authorized {
                    let content = UNMutableNotificationContent()
                    content.title = title
                    content.subtitle = subtitle
                    content.body = body
                    content.sound = .default
                    if let u = urlString, !u.isEmpty {
                        content.userInfo = ["url": u]
                    }
                    let req = UNNotificationRequest(
                        identifier: "ada.notify.\(UUID().uuidString)",
                        content: content,
                        trigger: nil
                    )
                    UNUserNotificationCenter.current().add(req) { [weak self] err in
                        if err != nil {
                            DispatchQueue.main.async {
                                self?.toastManager.show(title: title, subtitle: subtitle, body: body, urlString: urlString)
                            }
                        }
                    }
                } else {
                    self.toastManager.show(title: title, subtitle: subtitle, body: body, urlString: urlString)
                }
            }
        }

        if let s = speak?.trimmingCharacters(in: .whitespacesAndNewlines),
           !s.isEmpty,
           speaker.enabled,
           !isThinking,
           speech.mode != .activeListening,
           !speaker.isSpeaking {
            suppressNextFollowUp = true
            speaker.speak(s)
        }
    }

    // MARK: - Window & UI Construction

    private func configureWindow() {
        panel.delegate = self
        panel.level = .floating
        panel.isOpaque = false
        panel.backgroundColor = .clear
        panel.hasShadow = true
        panel.hidesOnDeactivate = false
        panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]

        vfx.material = theme.isDark ? .hudWindow : .popover
        vfx.blendingMode = .behindWindow
        vfx.state = .active
        vfx.wantsLayer = true
        vfx.layer?.cornerRadius = baseHeight / 2.0
        vfx.layer?.masksToBounds = true
        vfx.layer?.borderWidth = 0.0
        vfx.onHoverChanged = { [weak self] hovering in
            guard let self = self else { return }
            self.isHovering = hovering
            self.updateHoverControls(animated: true)
        }

        tintView.wantsLayer = true
        sheenLayer.startPoint = CGPoint(x: 0.0, y: 1.0)
        sheenLayer.endPoint = CGPoint(x: 1.0, y: 0.0)
        sheenLayer.locations = [0.0, 0.48, 1.0]
        tintView.layer?.addSublayer(sheenLayer)

        topHighlightLayer.startPoint = CGPoint(x: 0.0, y: 0.5)
        topHighlightLayer.endPoint = CGPoint(x: 1.0, y: 0.5)
        topHighlightLayer.locations = [0.0, 0.5, 1.0]
        tintView.layer?.addSublayer(topHighlightLayer)

        stateBorderLayer.startPoint = CGPoint(x: 0.0, y: 0.5)
        stateBorderLayer.endPoint = CGPoint(x: 1.0, y: 0.5)
        stateBorderMask.fillColor = nil
        stateBorderMask.strokeColor = NSColor.white.cgColor
        stateBorderMask.lineWidth = 2.0
        stateBorderLayer.mask = stateBorderMask
        tintView.layer?.addSublayer(stateBorderLayer)
        vfx.addSubview(tintView)

        vfx.addSubview(waveform)

        textField.isBordered = false
        textField.drawsBackground = false
        textField.focusRingType = .none
        textField.font = NSFont.systemFont(ofSize: 15.0, weight: .regular)
        textField.cell?.usesSingleLineMode = true
        textField.cell?.isScrollable = true
        textField.delegate = self
        textField.onCmdEnter = { [weak self] in
            self?.submitTextField(forceDeep: true)
        }
        textField.onF5 = { [weak self] in
            self?.toggleMicAction()
        }
        vfx.addSubview(textField)

        configurePillButton(voiceMenuButton, action: #selector(showVoicePopoverMenu), fontSize: 11.5, weight: .medium)
        configurePillButton(deepButton, action: #selector(toggleDeepArmed), fontSize: 11, weight: .semibold)
        configurePillButton(wakeButton, action: #selector(toggleWakeAction), fontSize: 11, weight: .semibold)

        vfx.addSubview(voiceMenuButton)
        vfx.addSubview(deepButton)
        vfx.addSubview(wakeButton)

        divider.wantsLayer = true
        divider.isHidden = true
        vfx.addSubview(divider)

        contactCardView.isHidden = true
        contactCardView.onAction = { [weak self] cmd in
            self?.dispatchToRouter(query: cmd, forceDeep: false, escalate: false, newSession: false)
        }
        vfx.addSubview(contactCardView)

        scrollView.hasVerticalScroller = false
        scrollView.scrollerStyle = .overlay
        scrollView.autohidesScrollers = true
        scrollView.drawsBackground = false
        scrollView.borderType = .noBorder
        scrollView.isHidden = true

        responseTextView.isEditable = false
        responseTextView.isSelectable = true
        responseTextView.drawsBackground = false
        responseTextView.font = NSFont.systemFont(ofSize: 14.0, weight: .regular)
        responseTextView.textContainerInset = NSSize(width: 6, height: 8)
        responseTextView.minSize = NSSize(width: 0, height: 0)
        responseTextView.maxSize = NSSize(width: CGFloat.greatestFiniteMagnitude, height: CGFloat.greatestFiniteMagnitude)
        responseTextView.isVerticallyResizable = true
        responseTextView.isHorizontallyResizable = false
        responseTextView.autoresizingMask = [.width]
        responseTextView.textContainer?.widthTracksTextView = true
        responseTextView.textContainer?.heightTracksTextView = false
        responseTextView.textContainer?.containerSize = NSSize(width: expandedWidth - 28, height: CGFloat.greatestFiniteMagnitude)
        scrollView.documentView = responseTextView
        vfx.addSubview(scrollView)

        metaPillView.wantsLayer = true
        metaPillView.layer?.cornerRadius = 9
        metaPillView.layer?.borderWidth = 0.75
        metaPillView.isHidden = true
        vfx.addSubview(metaPillView)

        metaDotView.wantsLayer = true
        metaDotView.layer?.cornerRadius = 2.5
        metaPillView.addSubview(metaDotView)

        metaLabel.font = NSFont.monospacedDigitSystemFont(ofSize: 10.5, weight: .medium)
        metaLabel.lineBreakMode = .byTruncatingTail
        metaPillView.addSubview(metaLabel)

        configureFooterButton(escalateButton, action: #selector(escalateLastTurn))
        configureFooterButton(muteSpeakButton, action: #selector(stopSpeakingAction))
        configureFooterButton(copyButton, action: #selector(copyResponseAction))
        configureFooterButton(resetButton, action: #selector(resetSessionAction))
        configureFooterButton(settingsButton, action: #selector(openPrivacySettings))

        for b in [escalateButton, muteSpeakButton, copyButton, resetButton, settingsButton] {
            b.isHidden = true
            vfx.addSubview(b)
        }

        panel.contentView = vfx
        updateHoverControls(animated: false)
    }

    private func configurePillButton(_ btn: NSButton, action: Selector, fontSize: CGFloat, weight: NSFont.Weight) {
        btn.isBordered = false
        btn.wantsLayer = true
        btn.layer?.cornerRadius = 8
        btn.font = NSFont.systemFont(ofSize: fontSize, weight: weight)
        btn.target = self
        btn.action = action
    }

    private func configureFooterButton(_ btn: NSButton, action: Selector) {
        btn.isBordered = false
        btn.wantsLayer = true
        btn.layer?.cornerRadius = 6
        btn.font = NSFont.systemFont(ofSize: 10.5, weight: .medium)
        btn.target = self
        btn.action = action
    }

    private func applyTheme() {
        theme = AdaTheme.load()
        panel.appearance = NSAppearance(named: theme.isDark ? .darkAqua : .aqua)
        vfx.material = theme.isDark ? .hudWindow : .popover
        vfx.layer?.borderColor = theme.border.cgColor

        if theme.isDark {
            tintView.layer?.backgroundColor = theme.bg.withAlphaComponent(0.72).cgColor
            sheenLayer.colors = [
                NSColor.white.withAlphaComponent(0.12).cgColor,
                NSColor.white.withAlphaComponent(0.015).cgColor,
                NSColor.white.withAlphaComponent(0.055).cgColor
            ]
            topHighlightLayer.colors = [
                NSColor.white.withAlphaComponent(0.0).cgColor,
                NSColor.white.withAlphaComponent(0.32).cgColor,
                NSColor.white.withAlphaComponent(0.0).cgColor
            ]
            sheenLayer.isHidden = false
            topHighlightLayer.isHidden = false
        } else {
            let wash = theme.bg.blended(withFraction: 0.45, of: .white)?.withAlphaComponent(0.78) ?? NSColor.white.withAlphaComponent(0.78)
            tintView.layer?.backgroundColor = wash.cgColor
            sheenLayer.isHidden = true
            topHighlightLayer.isHidden = true
        }

        waveform.barColor = (speech.mode == .activeListening && theme.isDark) ? theme.liveDot : theme.fg
        waveform.wakeEnabled = wakeWordEnabled
        waveform.deepMode = deepArmed
        textField.textColor = theme.fg
        textField.placeholderAttributedString = NSAttributedString(
            string: "Di «Ada…», pulsa F5 o escribe…",
            attributes: [
                .foregroundColor: theme.fg.withAlphaComponent(theme.isDark ? 0.36 : 0.42),
                .font: NSFont.systemFont(ofSize: 15.0, weight: .regular)
            ]
        )

        divider.layer?.backgroundColor = theme.fg.withAlphaComponent(theme.isDark ? 0.08 : 0.10).cgColor
        metaPillView.layer?.backgroundColor = (theme.isDark ? NSColor.white.withAlphaComponent(0.06) : theme.fg.withAlphaComponent(0.06)).cgColor
        metaPillView.layer?.borderColor = (theme.isDark ? NSColor.white.withAlphaComponent(0.10) : theme.fg.withAlphaComponent(0.10)).cgColor
        contactCardView.applyTheme(theme)
        responseTextView.textColor = theme.fg.withAlphaComponent(theme.isDark ? 0.94 : 1.0)
        metaLabel.textColor = theme.muted

        updateControlBadges()
    }

    private func updateStateBorderGlow() {
        let emerald = theme.liveDot
        let violet = AdaTheme.colorFromHex("#8b5cf6", fallback: .systemPurple)
        let cyan = AdaTheme.colorFromHex("#22d3ee", fallback: .systemTeal)
        let amber = theme.warnAccent
        let amberLight = AdaTheme.colorFromHex("#fbbf24", fallback: amber)
        let softWhite = AdaTheme.colorFromHex("#f4f5f8", fallback: .white)

        CATransaction.begin()
        CATransaction.setDisableActions(true)
        if speech.mode == .activeListening {
            stateBorderLayer.colors = [
                emerald.withAlphaComponent(0.58).cgColor,
                emerald.withAlphaComponent(0.28).cgColor,
                emerald.withAlphaComponent(0.52).cgColor
            ]
            metaDotView.layer?.backgroundColor = emerald.cgColor
        } else if isThinking {
            if deepArmed {
                stateBorderLayer.colors = [
                    amber.withAlphaComponent(0.62).cgColor,
                    amberLight.withAlphaComponent(0.45).cgColor,
                    amber.withAlphaComponent(0.58).cgColor
                ]
                metaDotView.layer?.backgroundColor = amberLight.cgColor
            } else {
                stateBorderLayer.colors = [
                    violet.withAlphaComponent(0.56).cgColor,
                    cyan.withAlphaComponent(0.54).cgColor,
                    violet.withAlphaComponent(0.45).cgColor
                ]
                metaDotView.layer?.backgroundColor = cyan.cgColor
            }
        } else if speaker.isSpeaking {
            stateBorderLayer.colors = [
                softWhite.withAlphaComponent(0.44).cgColor,
                emerald.withAlphaComponent(0.46).cgColor,
                softWhite.withAlphaComponent(0.32).cgColor
            ]
            metaDotView.layer?.backgroundColor = emerald.cgColor
        } else if deepArmed {
            stateBorderLayer.colors = [
                amber.withAlphaComponent(0.42).cgColor,
                amberLight.withAlphaComponent(0.28).cgColor
            ]
            metaDotView.layer?.backgroundColor = amberLight.cgColor
        } else {
            let edge = theme.isDark ? NSColor.white.withAlphaComponent(0.20) : theme.border
            stateBorderLayer.colors = [edge.cgColor, edge.withAlphaComponent(0.12).cgColor]
            metaDotView.layer?.backgroundColor = theme.muted.cgColor
        }
        CATransaction.commit()
    }

    private func updateHoverControls(animated: Bool) {
        let apply = {
            self.voiceMenuButton.animator().alphaValue = (self.isHovering || !self.speaker.enabled) ? 1.0 : 0.30
            self.deepButton.animator().alphaValue = (self.isHovering || self.deepArmed) ? 1.0 : 0.30
            self.resetButton.animator().alphaValue = self.isHovering ? 1.0 : 0.0
            self.copyButton.animator().alphaValue = self.isHovering ? 1.0 : 0.0
            self.escalateButton.animator().alphaValue = self.isHovering ? 1.0 : 0.0
            self.muteSpeakButton.animator().alphaValue = 1.0
            self.settingsButton.animator().alphaValue = 1.0
        }
        if animated {
            NSAnimationContext.runAnimationGroup { ctx in
                ctx.duration = 0.16
                ctx.timingFunction = CAMediaTimingFunction(name: .easeOut)
                apply()
            }
        } else {
            voiceMenuButton.alphaValue = (isHovering || !speaker.enabled) ? 1.0 : 0.30
            deepButton.alphaValue = (isHovering || deepArmed) ? 1.0 : 0.30
            resetButton.alphaValue = isHovering ? 1.0 : 0.0
            copyButton.alphaValue = isHovering ? 1.0 : 0.0
            escalateButton.alphaValue = isHovering ? 1.0 : 0.0
            muteSpeakButton.alphaValue = 1.0
            settingsButton.alphaValue = 1.0
        }
    }

    private func updateControlBadges() {
        let hairlineBorder = theme.isDark ? NSColor.white.withAlphaComponent(0.11).cgColor : theme.fg.withAlphaComponent(0.10).cgColor
        let glassFill = theme.isDark ? NSColor.white.withAlphaComponent(0.075).cgColor : theme.fg.withAlphaComponent(0.08).cgColor

        // Voice & settings popover button (always visible even when macOS menu bar auto-hides)
        voiceMenuButton.layer?.backgroundColor = glassFill
        voiceMenuButton.layer?.borderWidth = 0.75
        voiceMenuButton.layer?.borderColor = hairlineBorder
        let vSym = speaker.enabled ? "speaker.wave.2" : "speaker.slash"
        if let sym = NSImage(systemSymbolName: vSym, accessibilityDescription: "Voz y ajustes") {
            voiceMenuButton.image = sym
            voiceMenuButton.contentTintColor = speaker.enabled
                ? theme.fg.withAlphaComponent(0.78)
                : theme.fg.withAlphaComponent(0.38)
        }

        // Deep L2 pill
        deepButton.layer?.borderWidth = 0.75
        if deepArmed {
            if theme.isDark {
                deepButton.layer?.backgroundColor = theme.warnAccent.withAlphaComponent(0.18).cgColor
                deepButton.layer?.borderColor = theme.warnAccent.withAlphaComponent(0.50).cgColor
                let amberText = AdaTheme.colorFromHex("#fbbf24", fallback: theme.warnAccent)
                deepButton.attributedTitle = NSAttributedString(
                    string: "L2",
                    attributes: [.foregroundColor: amberText, .font: NSFont.systemFont(ofSize: 11, weight: .bold)]
                )
            } else {
                deepButton.layer?.backgroundColor = theme.fg.withAlphaComponent(0.88).cgColor
                deepButton.layer?.borderColor = theme.fg.withAlphaComponent(0.88).cgColor
                deepButton.attributedTitle = NSAttributedString(
                    string: "L2",
                    attributes: [.foregroundColor: theme.bg, .font: NSFont.systemFont(ofSize: 11, weight: .bold)]
                )
            }
        } else {
            deepButton.layer?.backgroundColor = glassFill
            deepButton.layer?.borderColor = hairlineBorder
            deepButton.attributedTitle = NSAttributedString(
                string: "L2",
                attributes: [.foregroundColor: theme.fg.withAlphaComponent(0.68), .font: NSFont.systemFont(ofSize: 11, weight: .semibold)]
            )
        }

        // Waveform tint sync (emerald while actively listening)
        let isListening = (speech.mode == .activeListening)
        waveform.barColor = (isListening && theme.isDark) ? theme.liveDot : theme.fg
        waveform.deepMode = deepArmed
        waveform.wakeEnabled = wakeWordEnabled
        updateStateBorderGlow()
        updateHoverControls(animated: false)

        // Wake "Ada" badge (matches ● Flashcards / ● Kandly emerald dot)
        wakeButton.layer?.borderWidth = 0.75
        let wakeTitle = NSMutableAttributedString(
            string: "●",
            attributes: [
                .foregroundColor: wakeWordEnabled ? theme.liveDot : theme.fg.withAlphaComponent(0.30),
                .font: NSFont.systemFont(ofSize: 9.5, weight: .bold)
            ]
        )
        wakeTitle.append(NSAttributedString(
            string: " Ada",
            attributes: [
                .foregroundColor: wakeWordEnabled ? theme.fg.withAlphaComponent(0.92) : theme.fg.withAlphaComponent(0.45),
                .font: NSFont.systemFont(ofSize: 11, weight: wakeWordEnabled ? .semibold : .medium)
            ]
        ))
        wakeButton.attributedTitle = wakeTitle
        wakeButton.layer?.backgroundColor = wakeWordEnabled
            ? (theme.isDark ? NSColor.white.withAlphaComponent(0.085).cgColor : theme.accent.withAlphaComponent(0.18).cgColor)
            : (theme.isDark ? NSColor.white.withAlphaComponent(0.045).cgColor : theme.fg.withAlphaComponent(0.06).cgColor)
        wakeButton.layer?.borderColor = wakeWordEnabled ? hairlineBorder : theme.fg.withAlphaComponent(0.06).cgColor

        for b in [escalateButton, copyButton, resetButton, settingsButton] {
            b.layer?.backgroundColor = glassFill
            b.layer?.borderWidth = 0.75
            b.layer?.borderColor = hairlineBorder
            b.attributedTitle = NSAttributedString(
                string: b.title,
                attributes: [.foregroundColor: theme.fg.withAlphaComponent(0.86), .font: NSFont.systemFont(ofSize: 10.5, weight: .medium)]
            )
        }
        // Subtle emerald-glass pill styling for active Silenciar button
        muteSpeakButton.layer?.backgroundColor = theme.liveDot.withAlphaComponent(0.18).cgColor
        muteSpeakButton.layer?.borderWidth = 0.75
        muteSpeakButton.layer?.borderColor = theme.liveDot.withAlphaComponent(0.44).cgColor
        muteSpeakButton.attributedTitle = NSAttributedString(
            string: muteSpeakButton.title,
            attributes: [.foregroundColor: theme.liveDot, .font: NSFont.systemFont(ofSize: 10.5, weight: .semibold)]
        )
    }

    private func layoutViews(height: CGFloat, animated: Bool = false) {
        let showDrawer = height > baseHeight + 4
        let targetW = showDrawer ? expandedWidth : compactWidth
        currentWidth = targetW
        if let screen = NSScreen.main?.visibleFrame {
            anchorX = screen.midX - (targetW / 2)
            anchorTopY = screen.maxY - 12
        }
        let newFrame = NSRect(x: anchorX, y: anchorTopY - height, width: targetW, height: height)
        let cornerR: CGFloat = showDrawer ? 22 : (baseHeight / 2.0)

        if animated {
            NSAnimationContext.runAnimationGroup { ctx in
                ctx.duration = 0.20
                ctx.timingFunction = CAMediaTimingFunction(name: .easeInEaseOut)
                panel.animator().setFrame(newFrame, display: true)
            }
        } else {
            panel.setFrame(newFrame, display: true, animate: false)
        }

        vfx.frame = NSRect(origin: .zero, size: newFrame.size)
        tintView.frame = vfx.bounds
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        vfx.layer?.cornerRadius = cornerR
        sheenLayer.frame = vfx.bounds
        topHighlightLayer.frame = CGRect(
            x: vfx.bounds.width * 0.14,
            y: vfx.bounds.height - 1,
            width: vfx.bounds.width * 0.72,
            height: 1
        )
        stateBorderLayer.frame = vfx.bounds
        stateBorderMask.path = CGPath(roundedRect: vfx.bounds, cornerWidth: cornerR, cornerHeight: cornerR, transform: nil)
        CATransaction.commit()

        let topY = height - baseHeight
        waveform.frame = NSRect(x: 14, y: topY + (baseHeight - 26) / 2, width: 26, height: 26)
        wakeButton.frame = NSRect(x: targetW - 64, y: topY + 13, width: 50, height: 26)
        deepButton.frame = NSRect(x: targetW - 97, y: topY + 13, width: 28, height: 26)
        voiceMenuButton.frame = NSRect(x: targetW - 130, y: topY + 13, width: 28, height: 26)
        textField.frame = NSRect(x: 48, y: topY + 14, width: targetW - 186, height: 24)

        divider.isHidden = !showDrawer
        scrollView.isHidden = !showDrawer
        metaPillView.isHidden = !showDrawer

        if showDrawer {
            let footerH: CGFloat = 34
            divider.frame = NSRect(x: 16, y: topY, width: targetW - 32, height: 1)
            let cardH = contactCardView.preferredHeight
            let scrollTopY: CGFloat
            if cardH > 0 {
                contactCardView.isHidden = false
                contactCardView.frame = NSRect(x: 16, y: topY - cardH - 8, width: targetW - 32, height: cardH)
                scrollTopY = topY - cardH - 14
            } else {
                contactCardView.isHidden = true
                scrollTopY = topY - 6
            }
            let scrollH = max(34, scrollTopY - footerH - 4)
            scrollView.frame = NSRect(x: 14, y: footerH + 4, width: targetW - 28, height: scrollH)
            let contentSize = scrollView.contentSize
            responseTextView.minSize = NSSize(width: 0, height: contentSize.height)
            responseTextView.frame.size.width = contentSize.width
            responseTextView.textContainer?.containerSize = NSSize(width: contentSize.width, height: CGFloat.greatestFiniteMagnitude)
            if let lm = responseTextView.layoutManager, let tc = responseTextView.textContainer {
                lm.ensureLayout(for: tc)
                let usedH = ceil(lm.usedRect(for: tc).height) + responseTextView.textContainerInset.height * 2
                responseTextView.frame.size.height = max(contentSize.height, usedH)
                scrollView.hasVerticalScroller = (usedH > scrollH + 2)
            } else {
                scrollView.hasVerticalScroller = false
            }

            var rx = targetW - 16
            let buttons: [(NSButton, CGFloat, Bool)] = [
                (resetButton, 48, true),
                (copyButton, 48, hasResponse),
                (escalateButton, 68, hasResponse && !isThinking),
                (muteSpeakButton, 64, speaker.isSpeaking),
                (settingsButton, 102, showPrivacyButton)
            ]
            for (btn, bw, visible) in buttons {
                btn.isHidden = !visible
                if visible {
                    rx -= bw
                    btn.frame = NSRect(x: rx, y: 7, width: bw, height: 22)
                    rx -= 6
                }
            }
            let metaTextW = ceil((metaLabel.stringValue as NSString).size(withAttributes: [.font: metaLabel.font ?? NSFont.systemFont(ofSize: 10.5)]).width)
            let maxPillW = max(90, rx - 24)
            let pillW = min(maxPillW, metaTextW + 24)
            metaPillView.frame = NSRect(x: 16, y: 8, width: pillW, height: 20)
            metaDotView.frame = NSRect(x: 7, y: 7.5, width: 5, height: 5)
            metaLabel.frame = NSRect(x: 16, y: 2, width: max(60, pillW - 22), height: 15)
        } else {
            contactCardView.isHidden = true
            for b in [escalateButton, muteSpeakButton, copyButton, resetButton, settingsButton] {
                b.isHidden = true
            }
        }
    }

    private func responseAttributes() -> [NSAttributedString.Key: Any] {
        let para = NSMutableParagraphStyle()
        para.lineSpacing = 4.5
        return [
            .font: NSFont.systemFont(ofSize: 14.0, weight: .regular),
            .foregroundColor: theme.fg.withAlphaComponent(theme.isDark ? 0.94 : 1.0),
            .paragraphStyle: para
        ]
    }

    private func computeDrawerHeight(for text: String) -> CGFloat {
        let attr = NSAttributedString(string: text, attributes: responseAttributes())
        let box = attr.boundingRect(
            with: NSSize(width: expandedWidth - 46, height: 1200),
            options: [.usesLineFragmentOrigin, .usesFontLeading]
        )
        let textH = min(240, max(48, ceil(box.height) + 26))
        let cardH = contactCardView.preferredHeight
        let cardExtra: CGFloat = cardH > 0 ? (cardH + 10) : 0
        return baseHeight + cardExtra + textH + 44
    }

    // MARK: - Menu Bar

    private func setupMenuBar() {
        let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
        statusItem = item

        let menu = NSMenu()
        let talkItem = NSMenuItem(title: "Hablar con Ada (F5 / Alt+V)", action: #selector(menuTalkAction), keyEquivalent: "")
        talkItem.target = self
        menu.addItem(talkItem)

        let textItem = NSMenuItem(title: "Escribir a Ada (Alt+Shift+G)", action: #selector(menuTextAction), keyEquivalent: "")
        textItem.target = self
        menu.addItem(textItem)

        menu.addItem(NSMenuItem.separator())

        let wItem = NSMenuItem(title: "Escucha \"Ada\" (Wake Word)", action: #selector(toggleWakeAction), keyEquivalent: "")
        wItem.target = self
        wItem.state = wakeWordEnabled ? .on : .off
        wakeMenuItem = wItem
        menu.addItem(wItem)

        let dItem = NSMenuItem(title: "Modo Profundo (Nivel 2)", action: #selector(toggleDeepArmed), keyEquivalent: "")
        dItem.target = self
        dItem.state = deepArmed ? .on : .off
        deepMenuItem = dItem
        menu.addItem(dItem)

        let tItem = NSMenuItem(title: "Voz de Ada (TTS es-MX)", action: #selector(toggleTTSAction), keyEquivalent: "")
        tItem.target = self
        tItem.state = speaker.enabled ? .on : .off
        ttsMenuItem = tItem
        menu.addItem(tItem)

        let cItem = NSMenuItem(title: "Conversación continua", action: #selector(toggleContinuousAction), keyEquivalent: "")
        cItem.target = self
        cItem.state = continuousConversationEnabled ? .on : .off
        continuousMenuItem = cItem
        menu.addItem(cItem)

        let voicePickerParent = NSMenuItem(title: "Voz de Ada", action: nil, keyEquivalent: "")
        let voiceSubmenu = NSMenu(title: "Voz de Ada")
        voiceMenuItems = []
        for opt in kAdaVoiceOptions {
            let vItem = NSMenuItem(title: opt.label, action: #selector(selectVoiceAction(_:)), keyEquivalent: "")
            vItem.target = self
            vItem.representedObject = opt.id
            vItem.state = (opt.id == speaker.voiceID) ? .on : .off
            voiceSubmenu.addItem(vItem)
            voiceMenuItems.append(vItem)
        }
        voicePickerParent.submenu = voiceSubmenu
        menu.addItem(voicePickerParent)

        let resetItem = NSMenuItem(title: "Nueva conversación", action: #selector(resetSessionAction), keyEquivalent: "")
        resetItem.target = self
        menu.addItem(resetItem)

        menu.addItem(NSMenuItem.separator())

        let permItem = NSMenuItem(title: "Abrir permisos de Micrófono / Voz…", action: #selector(openPrivacySettings), keyEquivalent: "")
        permItem.target = self
        menu.addItem(permItem)

        let dictItem = NSMenuItem(title: "Abrir Teclado > Dictado…", action: #selector(openDictationSettings), keyEquivalent: "")
        dictItem.target = self
        menu.addItem(dictItem)

        let quitItem = NSMenuItem(title: "Salir de Ada", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
        menu.addItem(quitItem)

        item.menu = menu
        updateStatusIcon()
    }

    private func updateStatusIcon() {
        guard let btn = statusItem?.button else { return }
        let symName: String
        if speech.mode == .activeListening {
            symName = "mic.fill"
        } else if isThinking {
            symName = "sparkles"
        } else if speaker.isSpeaking {
            symName = "speaker.wave.2.fill"
        } else if hasPermissionProblem {
            symName = "mic.slash"
        } else if wakeWordEnabled {
            symName = "waveform.circle.fill"
        } else {
            symName = "waveform.circle"
        }
        if let img = NSImage(systemSymbolName: symName, accessibilityDescription: "Ada") {
            img.isTemplate = true
            btn.image = img
        }
        wakeMenuItem?.state = wakeWordEnabled ? .on : .off
        deepMenuItem?.state = deepArmed ? .on : .off
        ttsMenuItem?.state = speaker.enabled ? .on : .off
        continuousMenuItem?.state = continuousConversationEnabled ? .on : .off
        for vItem in voiceMenuItems {
            let vid = vItem.representedObject as? String
            vItem.state = (vid == speaker.voiceID) ? .on : .off
        }
        updateControlBadges()
    }

    // MARK: - Speech & Speaker Callbacks

    private func setInputText(_ text: String) {
        isProgrammaticTextUpdate = true
        textField.stringValue = text
        clearTextFieldSelection()
        isProgrammaticTextUpdate = false
    }

    private func clearTextFieldSelection() {
        if let editor = textField.currentEditor() {
            editor.selectedRange = NSRange(location: textField.stringValue.utf16.count, length: 0)
        }
    }

    private func configureCallbacks() {
        speech.shouldResumeWakeStandby = { [weak self] in
            guard let self = self else { return false }
            return self.wakeWordEnabled && !self.speaker.isSpeaking && !self.isThinking
        }

        speech.onWakeTriggered = { [weak self] trailing in
            guard let self = self else { return }
            adaLog("Wake activado (trailing_len=\(trailing.count))")
            self.playWakeChime()
            self.speaker.stop()
            self.applyTheme()
            self.showPrivacyButton = false
            self.hasPermissionProblem = false
            self.dictationDisabled = false
            self.notifiedDictationDisabled = false
            self.setInputText(trailing)
            if !self.panel.isVisible {
                self.layoutViews(height: self.baseHeight)
            }
            NSApp.activate(ignoringOtherApps: true)
            self.panel.makeKeyAndOrderFront(nil)
            self.panel.makeFirstResponder(self.textField)
            self.waveform.state = .listening
            self.updateStatusIcon()
        }

        speech.onPartialTranscript = { [weak self] partial in
            guard let self = self else { return }
            self.dictationDisabled = false
            self.hasPermissionProblem = false
            self.setInputText(partial)
        }

        speech.onFinalCommand = { [weak self] cmd in
            guard let self = self else { return }
            let wasFollowUp = self.inFollowUpListening
            self.inFollowUpListening = false
            if wasFollowUp && Self.isConversationClosingPhrase(cmd) {
                self.suppressNextFollowUp = true
                self.setInputText("")
                self.hideOverlay()
                return
            }
            self.suppressNextFollowUp = false
            self.setInputText(cmd)
            self.dispatchToRouter(query: cmd, forceDeep: self.deepArmed, escalate: false, newSession: false)
        }

        speech.onListeningTimeout = { [weak self] in
            guard let self = self else { return }
            self.waveform.state = .idle
            if self.inFollowUpListening {
                self.inFollowUpListening = false
                if self.hasResponse {
                    self.metaLabel.stringValue = "Listo · di «Ada» o pulsa F5"
                }
                self.restoreWakeIfEnabled()
            } else if !self.isThinking && !self.hasResponse {
                self.hideOverlay()
            } else {
                self.restoreWakeIfEnabled()
            }
            self.updateStatusIcon()
        }

        speech.onAudioLevel = { [weak self] lvl in
            self?.waveform.setLiveLevel(lvl)
        }

        speech.onPermissionError = { [weak self] msg in
            guard let self = self else { return }
            adaLog("Permission error: \(msg)")
            self.hasPermissionProblem = true
            self.dictationDisabled = false
            self.showPrivacyButton = true
            self.settingsButton.title = "Abrir Privacidad"
            self.hasResponse = false
            self.waveform.state = .idle
            // Do not pop an unsolicited overlay on silent --background login; show when user interacts or panel is visible.
            if self.panel.isVisible || !self.startInBackground {
                self.showDrawerText(msg, meta: "Permisos macOS requeridos")
            }
            self.updateStatusIcon()
        }

        speech.onDictationDisabled = { [weak self] msg in
            guard let self = self else { return }
            self.hasPermissionProblem = true
            self.dictationDisabled = true
            self.showPrivacyButton = true
            self.settingsButton.title = "Abrir Dictado"
            self.hasResponse = false
            self.waveform.state = .idle
            if self.panel.isVisible || !self.startInBackground {
                self.showDrawerText(msg, meta: "Dictado desactivado en macOS")
            } else if !self.notifiedDictationDisabled {
                self.notifiedDictationDisabled = true
                self.notifyUser("Activa Dictado en Ajustes > Teclado para usar \"Ada\"")
            }
            self.updateStatusIcon()
        }

        speech.onModeChanged = { [weak self] mode in
            guard let self = self else { return }
            if (mode == .activeListening || mode == .wakeStandby) && !self.dictationDisabled {
                self.hasPermissionProblem = false
            }
            if mode == .activeListening {
                self.waveform.state = .listening
            } else if !self.isThinking && !self.speaker.isSpeaking {
                self.waveform.state = .idle
            }
            self.updateStatusIcon()
        }

        speaker.onSpeakingChanged = { [weak self] speaking in
            guard let self = self else { return }
            if speaking {
                self.followUpWorkItem?.cancel()
                self.followUpWorkItem = nil
                self.speech.suspendForTTS()
                self.waveform.state = .speaking
            } else {
                self.followUpWorkItem?.cancel()
                self.followUpWorkItem = nil
                if !self.isThinking && self.speech.mode != .activeListening {
                    self.waveform.state = .idle
                }
                let shouldFollowUp = self.continuousConversationEnabled
                    && self.panel.isVisible
                    && self.hasResponse
                    && !self.isThinking
                    && !self.suppressNextFollowUp
                if shouldFollowUp {
                    let work = DispatchWorkItem { [weak self] in
                        guard let self = self,
                              self.continuousConversationEnabled,
                              self.panel.isVisible,
                              !self.speaker.isSpeaking,
                              !self.isThinking,
                              !self.suppressNextFollowUp,
                              self.speech.mode == .idle else { return }
                        self.inFollowUpListening = true
                        self.setInputText("")
                        self.metaLabel.stringValue = "Escuchando continuación… (di «gracias» o Esc)"
                        self.speech.startActiveListening(noSpeechTimeout: 5.5)
                    }
                    self.followUpWorkItem = work
                    DispatchQueue.main.asyncAfter(deadline: .now() + 0.28, execute: work)
                } else {
                    self.suppressNextFollowUp = false
                    self.inFollowUpListening = false
                    self.speech.resumeAfterTTS(wakeEnabled: self.wakeWordEnabled)
                }
            }
            if self.panel.isVisible && self.hasResponse {
                self.layoutViews(height: self.computeDrawerHeight(for: self.currentResponseText))
            }
            self.updateStatusIcon()
        }
    }

    private static let closingPhrases: Set<String> = [
        "gracias", "muchas gracias", "mil gracias", "eso es todo", "es todo",
        "listo", "nada mas", "adios", "chao", "bye", "hasta luego",
        "nos vemos", "ya esta", "perfecto gracias", "ok gracias"
    ]

    private static func isConversationClosingPhrase(_ text: String) -> Bool {
        let folded = text
            .folding(options: [.diacriticInsensitive, .caseInsensitive], locale: Locale(identifier: "es_MX"))
            .trimmingCharacters(in: CharacterSet.whitespacesAndNewlines.union(CharacterSet(charactersIn: ",:;.-!?¿¡")))
        return closingPhrases.contains(folded)
    }

    private func playWakeChime() {
        if let snd = NSSound(named: NSSound.Name("Tink")) {
            snd.volume = 0.28
            snd.play()
        }
    }

    private func restoreWakeIfEnabled() {
        if wakeWordEnabled && !speaker.isSpeaking && !isThinking && speech.mode == .idle {
            speech.startWakeStandby()
        }
    }

    // MARK: - Overlay Visibility & Actions

    func showOverlay(startVoice: Bool) {
        applyTheme()
        speaker.stop()
        showPrivacyButton = false
        if !hasResponse {
            layoutViews(height: baseHeight, animated: true)
        } else {
            layoutViews(height: computeDrawerHeight(for: currentResponseText), animated: true)
        }
        NSApp.activate(ignoringOtherApps: true)
        panel.makeKeyAndOrderFront(nil)
        panel.makeFirstResponder(textField)

        if startVoice {
            dictationDisabled = false
            notifiedDictationDisabled = false
            setInputText("")
            speech.startActiveListening()
        } else {
            if speech.mode == .activeListening {
                speech.stopAll()
                restoreWakeIfEnabled()
            }
            textField.selectText(nil)
        }
        updateStatusIcon()
    }

    func hideOverlay() {
        followUpWorkItem?.cancel()
        followUpWorkItem = nil
        inFollowUpListening = false
        suppressNextFollowUp = true
        if speech.mode == .activeListening {
            speech.stopAll()
        }
        panel.orderOut(nil)
        waveform.state = speaker.isSpeaking ? .speaking : .idle
        restoreWakeIfEnabled()
        updateStatusIcon()
    }

    private func showDrawerText(_ text: String, meta: String, scrollToTop: Bool = true, animated: Bool = false) {
        currentResponseText = text
        let attr = NSAttributedString(string: text, attributes: responseAttributes())
        responseTextView.textStorage?.setAttributedString(attr)
        metaLabel.stringValue = meta
        updateStateBorderGlow()
        let h = computeDrawerHeight(for: text)
        layoutViews(height: h, animated: animated)
        if scrollToTop {
            responseTextView.scrollToBeginningOfDocument(nil)
        } else {
            responseTextView.scrollToEndOfDocument(nil)
        }
        if !panel.isVisible {
            NSApp.activate(ignoringOtherApps: true)
            panel.makeKeyAndOrderFront(nil)
        }
    }

    private func dispatchToRouter(query: String, forceDeep: Bool, escalate: Bool, newSession: Bool) {
        let trimmed = query.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty || escalate || newSession else { return }

        let isPureReset = newSession && trimmed.isEmpty && !escalate

        followUpWorkItem?.cancel()
        followUpWorkItem = nil
        inFollowUpListening = false
        suppressNextFollowUp = false
        speaker.stop()
        if speech.mode == .activeListening {
            speech.stopAll()
        }

        isThinking = true
        showPrivacyButton = false
        currentContactCard = nil
        contactCardView.configure(with: nil, theme: theme)
        clearTextFieldSelection()
        sentenceChunker.reset()
        if speaker.enabled && !isPureReset {
            speaker.beginStreamSession()
        }
        waveform.state = .thinking
        let thinkingMsg = (forceDeep || escalate)
            ? "Pensando en Nivel 2 (Neon)…"
            : (isPureReset ? "Reiniciando conversación…" : "Consultando a Ada…")
        showDrawerText(thinkingMsg, meta: (forceDeep || escalate) ? "L2 · Profundo" : "Enrutando…", scrollToTop: true, animated: true)
        updateStatusIcon()

        router.send(
            query: trimmed,
            deep: forceDeep,
            escalate: escalate,
            newSession: newSession,
            onDelta: { [weak self] partial in
                guard let self = self, self.isThinking else { return }
                self.showDrawerText(partial, meta: "L1 · respondiendo…", scrollToTop: false)
                if self.speaker.enabled && !isPureReset {
                    let chunks = self.sentenceChunker.feedDelta(partial)
                    for chunk in chunks {
                        self.speaker.enqueueStreamChunk(chunk)
                    }
                }
            },
            onStatus: { [weak self] statusMsg in
                guard let self = self, self.isThinking else { return }
                self.metaLabel.stringValue = statusMsg
            },
            completion: { [weak self] resp in
                guard let self = self else { return }
                self.isThinking = false
                self.deepArmed = false
                self.hasResponse = !isPureReset && resp.ok
                self.currentContactCard = isPureReset ? nil : resp.contactCard
                self.contactCardView.configure(with: self.currentContactCard, theme: self.theme)

                let tierTag: String
                switch resp.tier {
                case 0: tierTag = "L0 · Local"
                case 2: tierTag = "L2 · \(self.shortModelName(resp.model))"
                default: tierTag = "L1 · \(self.shortModelName(resp.model))"
                }
                let meta = String(format: "%@ · %.2fs", tierTag, resp.elapsedSeconds)
                self.showDrawerText(resp.displayText, meta: meta, scrollToTop: true)

                if self.speaker.enabled && !isPureReset {
                    if !resp.ok && self.sentenceChunker.emittedAny {
                        self.speaker.stop()
                        if !resp.spokenText.isEmpty {
                            self.speaker.speak(resp.spokenText)
                        } else {
                            self.waveform.state = .idle
                            self.restoreWakeIfEnabled()
                        }
                    } else {
                        let remaining = self.sentenceChunker.finish(
                            finalDisplayText: resp.displayText,
                            fallbackSpokenText: resp.spokenText
                        )
                        for chunk in remaining {
                            self.speaker.enqueueStreamChunk(chunk)
                        }
                        let willSpeak = self.speaker.finishStreamSession()
                        if !willSpeak {
                            self.waveform.state = .idle
                            self.restoreWakeIfEnabled()
                        }
                    }
                } else {
                    self.waveform.state = .idle
                    self.restoreWakeIfEnabled()
                }
                self.updateStatusIcon()
            }
        )
    }

    private func shortModelName(_ model: String) -> String {
        if model.contains("orchestrator") { return "orchestrator-neon" }
        if model.contains("neon-high") { return "neon-high" }
        if model.contains("helium-xhigh") { return "helium-xhigh" }
        if model.contains("helium-high") { return "helium-high" }
        if model.contains("helium-medium") { return "helium-medium" }
        if model.contains("helium-low") { return "helium-low" }
        if model.contains("hydrogen-low") { return "hydrogen-low" }
        return model
    }

    private func submitTextField(forceDeep: Bool) {
        let q = textField.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
        if q.isEmpty { return }
        dispatchToRouter(query: q, forceDeep: forceDeep || deepArmed, escalate: false, newSession: false)
    }

    // MARK: - Distributed Commands (Hotkeys / ada_ctl.sh)

    @objc private func handleDistributedCommand(_ note: Notification) {
        guard let cmd = note.object as? String else { return }
        DispatchQueue.main.async {
            self.dispatchAction(cmd)
        }
    }

    private func dispatchAction(_ action: String) {
        switch action {
        case "toggle_voice":
            if panel.isVisible {
                if speech.mode == .activeListening {
                    speech.commitCurrentCommandNow()
                } else {
                    hideOverlay()
                }
            } else {
                showOverlay(startVoice: true)
            }
        case "voice":
            showOverlay(startVoice: true)
        case "mic":
            toggleMicAction()
        case "text":
            if panel.isVisible && speech.mode != .activeListening {
                hideOverlay()
            } else {
                showOverlay(startVoice: false)
            }
        case "toggle_wake":
            toggleWakeAction()
        case "wake_on":
            if !wakeWordEnabled { toggleWakeAction() }
        case "wake_off":
            if wakeWordEnabled { toggleWakeAction() }
        case "stop":
            followUpWorkItem?.cancel()
            followUpWorkItem = nil
            inFollowUpListening = false
            suppressNextFollowUp = true
            speaker.stop()
            router.cancelActive()
            isThinking = false
            hideOverlay()
        case "reset":
            resetSessionAction()
        case "deep":
            deepArmed = true
            showOverlay(startVoice: false)
        case "theme_reload":
            applyTheme()
        default:
            break
        }
    }

    // MARK: - Window & TextField Delegates

    func windowDidResignKey(_ notification: Notification) {
        // Never dismiss mid-capture or mid-response; stay unobtrusively open until done or Esc.
        if !isThinking && speech.mode != .activeListening && !speaker.isSpeaking {
            hideOverlay()
        }
    }

    func controlTextDidChange(_ obj: Notification) {
        // Ignore programmatic transcript updates; stop active dictation only when user types manually.
        guard !isProgrammaticTextUpdate else { return }
        if speech.mode == .activeListening && panel.firstResponder != nil {
            speech.stopAll()
            waveform.state = .idle
            updateStatusIcon()
        }
    }

    func control(_ control: NSControl, textView: NSTextView, doCommandBy commandSelector: Selector) -> Bool {
        if commandSelector == #selector(NSResponder.cancelOperation(_:)) {
            followUpWorkItem?.cancel()
            followUpWorkItem = nil
            inFollowUpListening = false
            suppressNextFollowUp = true
            if speaker.isSpeaking {
                speaker.stop()
                return true
            }
            if isThinking {
                router.cancelActive()
                isThinking = false
                waveform.state = .idle
            }
            hideOverlay()
            return true
        }
        if commandSelector == #selector(NSResponder.insertNewline(_:)) {
            submitTextField(forceDeep: false)
            return true
        }
        return false
    }

    // MARK: - UI Button & Menu Actions

    @objc private func menuTalkAction() { showOverlay(startVoice: true) }
    @objc private func menuTextAction() { showOverlay(startVoice: false) }

    @objc private func toggleDeepArmed() {
        deepArmed.toggle()
        updateStatusIcon()
    }

    @objc private func toggleMicAction() {
        followUpWorkItem?.cancel()
        followUpWorkItem = nil
        inFollowUpListening = false
        if !panel.isVisible {
            suppressNextFollowUp = false
            showOverlay(startVoice: true)
            return
        }
        if speech.mode == .activeListening {
            speech.commitCurrentCommandNow()
        } else {
            // Instant barge-in: silence Ada cleanly without triggering follow-up, then listen right away.
            if speaker.isSpeaking {
                suppressNextFollowUp = true
                speaker.stop()
            }
            suppressNextFollowUp = false
            dictationDisabled = false
            notifiedDictationDisabled = false
            setInputText("")
            speech.startActiveListening()
        }
        updateStatusIcon()
    }

    @objc private func showVoicePopoverMenu() {
        let menu = NSMenu(title: "Voz de Ada")

        // Speed slider header widget
        let sliderContainer = NSView(frame: NSRect(x: 0, y: 0, width: 240, height: 54))
        let lbl = NSTextField(labelWithString: String(format: "Velocidad: %.2f×", speaker.speechRate))
        lbl.frame = NSRect(x: 16, y: 29, width: 146, height: 17)
        lbl.font = NSFont.systemFont(ofSize: 11.5, weight: .semibold)
        lbl.textColor = .labelColor
        sliderContainer.addSubview(lbl)
        self.speedValueLabel = lbl

        let testBtn = NSButton(title: "Probar", target: self, action: #selector(testVoiceSpeedAction))
        testBtn.frame = NSRect(x: 168, y: 27, width: 56, height: 20)
        testBtn.bezelStyle = .inline
        testBtn.font = NSFont.systemFont(ofSize: 10.5, weight: .medium)
        sliderContainer.addSubview(testBtn)

        let slider = NSSlider(
            value: speaker.speechRate,
            minValue: 0.80,
            maxValue: 1.60,
            target: self,
            action: #selector(speedSliderChanged(_:))
        )
        slider.frame = NSRect(x: 16, y: 6, width: 208, height: 20)
        slider.isContinuous = true
        sliderContainer.addSubview(slider)

        let sliderItem = NSMenuItem()
        sliderItem.view = sliderContainer
        menu.addItem(sliderItem)
        menu.addItem(NSMenuItem.separator())

        let header = NSMenuItem(title: "Voz de Ada", action: nil, keyEquivalent: "")
        header.isEnabled = false
        menu.addItem(header)

        for opt in kAdaVoiceOptions {
            let item = NSMenuItem(title: opt.label, action: #selector(selectVoiceAction(_:)), keyEquivalent: "")
            item.target = self
            item.representedObject = opt.id
            item.state = (opt.id == speaker.voiceID) ? .on : .off
            menu.addItem(item)
        }

        menu.addItem(NSMenuItem.separator())

        let ttsItem = NSMenuItem(title: "Voz hablada (TTS)", action: #selector(toggleTTSAction), keyEquivalent: "")
        ttsItem.target = self
        ttsItem.state = speaker.enabled ? .on : .off
        menu.addItem(ttsItem)

        let contItem = NSMenuItem(title: "Conversación continua", action: #selector(toggleContinuousAction), keyEquivalent: "")
        contItem.target = self
        contItem.state = continuousConversationEnabled ? .on : .off
        menu.addItem(contItem)

        let wakeItem = NSMenuItem(title: "Escucha \"Ada\" (Wake Word)", action: #selector(toggleWakeAction), keyEquivalent: "")
        wakeItem.target = self
        wakeItem.state = wakeWordEnabled ? .on : .off
        menu.addItem(wakeItem)

        menu.addItem(NSMenuItem.separator())

        let dictItem = NSMenuItem(title: "Abrir Teclado > Dictado…", action: #selector(openDictationSettings), keyEquivalent: "")
        dictItem.target = self
        menu.addItem(dictItem)

        let permItem = NSMenuItem(title: "Abrir permisos de Micrófono / Voz…", action: #selector(openPrivacySettings), keyEquivalent: "")
        permItem.target = self
        menu.addItem(permItem)

        menu.popUp(positioning: nil, at: NSPoint(x: 0, y: -4), in: voiceMenuButton)
    }

    @objc private func speedSliderChanged(_ sender: NSSlider) {
        let snapped = (round(sender.doubleValue * 20.0) / 20.0)
        let rate = min(1.60, max(0.80, snapped))
        speaker.speechRate = rate
        UserDefaults.standard.set(rate, forKey: kSpeedPrefKey)
        speedValueLabel?.stringValue = String(format: "Velocidad: %.2f×", rate)
    }

    @objc private func testVoiceSpeedAction() {
        guard speaker.enabled else { return }
        suppressNextFollowUp = true
        speaker.speak("Hola, así suena mi voz a esta velocidad.")
    }

    @objc private func toggleContinuousAction() {
        continuousConversationEnabled.toggle()
        UserDefaults.standard.set(continuousConversationEnabled, forKey: kContinuousConvKey)
        if !continuousConversationEnabled {
            followUpWorkItem?.cancel()
            followUpWorkItem = nil
            inFollowUpListening = false
        }
        updateStatusIcon()
    }

    @objc private func selectVoiceAction(_ sender: NSMenuItem) {
        guard let vid = sender.representedObject as? String else { return }
        speaker.voiceID = vid
        UserDefaults.standard.set(vid, forKey: kVoicePrefKey)
        updateStatusIcon()
        if speaker.enabled {
            suppressNextFollowUp = true
            speaker.speak("Hola, soy Ada. ¿Qué te parece esta voz?")
        }
    }

    @objc private func toggleWakeAction() {
        wakeWordEnabled.toggle()
        UserDefaults.standard.set(wakeWordEnabled, forKey: kWakePrefKey)
        if wakeWordEnabled {
            dictationDisabled = false
            notifiedDictationDisabled = false
            if speech.mode == .idle && !speaker.isSpeaking {
                speech.startWakeStandby()
            }
            notifyUser("Escucha \"Ada\" activada")
        } else {
            if speech.mode == .wakeStandby {
                speech.stopAll()
            }
            notifyUser("Escucha \"Ada\" desactivada")
        }
        updateStatusIcon()
    }

    @objc private func toggleTTSAction() {
        speaker.enabled.toggle()
        UserDefaults.standard.set(speaker.enabled, forKey: kTTSPrefKey)
        if !speaker.enabled {
            speaker.stop()
        }
        updateStatusIcon()
    }

    @objc private func escalateLastTurn() {
        dispatchToRouter(query: "", forceDeep: true, escalate: true, newSession: false)
    }

    @objc private func stopSpeakingAction() {
        followUpWorkItem?.cancel()
        followUpWorkItem = nil
        inFollowUpListening = false
        suppressNextFollowUp = true
        speaker.stop()
    }

    @objc private func copyResponseAction() {
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(currentResponseText, forType: .string)
        metaLabel.stringValue = "Copiado al portapapeles"
    }

    @objc private func resetSessionAction() {
        hasResponse = false
        currentResponseText = ""
        currentContactCard = nil
        contactCardView.configure(with: nil, theme: theme)
        setInputText("")
        dispatchToRouter(query: "", forceDeep: false, escalate: false, newSession: true)
    }

    @objc private func openPrivacySettings() {
        if dictationDisabled {
            openDictationSettings()
            return
        }
        if let url = URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone") {
            NSWorkspace.shared.open(url)
        }
    }

    @objc private func openDictationSettings() {
        if let url = URL(string: "x-apple.systempreferences:com.apple.Keyboard-Settings.extension"),
           NSWorkspace.shared.open(url) {
            return
        }
        if let fallback = URL(string: "x-apple.systempreferences:com.apple.preference.keyboard") {
            NSWorkspace.shared.open(fallback)
        }
    }

    private func notifyUser(_ msg: String) {
        let proc = Process()
        proc.executableURL = URL(fileURLWithPath: "/usr/bin/osascript")
        let safe = msg.replacingOccurrences(of: "\"", with: "\\\"")
        proc.arguments = ["-e", "display notification \"\(safe)\" with title \"Ada\""]
        try? proc.run()
    }
}

// MARK: - Edit Menu Helper

func installEditMenu() {
    let mainMenu = NSMenu()
    let appItem = NSMenuItem()
    let appMenu = NSMenu()
    appMenu.addItem(withTitle: "Salir de Ada", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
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

// MARK: - Entrypoint & Headless Self-Test Modes

let args = Array(CommandLine.arguments.dropFirst())

if args.first == "--check" {
    let r = SFSpeechRecognizer(locale: Locale(identifier: "es-MX"))
    let onDev = r?.supportsOnDeviceRecognition ?? false
    let avail = r?.isAvailable ?? false
    let ax = AXIsProcessTrusted()
    print("{\"ok\":true,\"locale\":\"es-MX\",\"available\":\(avail),\"on_device\":\(onDev),\"ax_trusted\":\(ax)}")
    exit(0)
}

if args.first == "--test-wake" {
    let input = args.dropFirst().joined(separator: " ")
    if let m = WakeWordDetector.detect(in: input) {
        let escaped = m.command.replacingOccurrences(of: "\\", with: "\\\\").replacingOccurrences(of: "\"", with: "\\\"")
        print("{\"triggered\":true,\"command\":\"\(escaped)\"}")
    } else {
        print("{\"triggered\":false,\"command\":\"\"}")
    }
    exit(0)
}

if args.first == "--test-strip-leading" {
    let input = args.dropFirst().joined(separator: " ")
    let stripped = WakeWordDetector.stripLeadingWake(from: input)
    let escaped = stripped.replacingOccurrences(of: "\\", with: "\\\\").replacingOccurrences(of: "\"", with: "\\\"")
    print("{\"command\":\"\(escaped)\"}")
    exit(0)
}

if args.first == "--test-chunker" {
    let rawArg = args.dropFirst().joined(separator: " ")
    var chunker = AdaSentenceChunker()
    var deltaEvents: [[String]] = []
    var finalText = rawArg
    var fallbackSpoken = ""
    if let data = rawArg.data(using: .utf8),
       let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any] {
        let deltas = (obj["deltas"] as? [String]) ?? []
        finalText = (obj["final"] as? String) ?? (deltas.last ?? "")
        fallbackSpoken = (obj["fallback"] as? String) ?? ""
        for d in deltas {
            deltaEvents.append(chunker.feedDelta(d))
        }
    } else if !rawArg.isEmpty {
        deltaEvents.append(chunker.feedDelta(rawArg))
    }
    let finished = chunker.finish(finalDisplayText: finalText, fallbackSpokenText: fallbackSpoken)
    let out: [String: Any] = [
        "delta_chunks": deltaEvents,
        "finish_chunks": finished,
        "all_chunks": deltaEvents.flatMap { $0 } + finished
    ]
    if let jsonData = try? JSONSerialization.data(withJSONObject: out),
       let jsonStr = String(data: jsonData, encoding: .utf8) {
        print(jsonStr)
    }
    exit(0)
}

// Single-instance check: forward command to existing Ada.app instance if already running.
let running = NSRunningApplication.runningApplications(withBundleIdentifier: kAdaBundleID)
    .filter { $0.processIdentifier != ProcessInfo.processInfo.processIdentifier }

if !running.isEmpty {
    let cmd: String
    if let idx = args.firstIndex(of: "--action"), idx + 1 < args.count {
        cmd = args[idx + 1]
    } else if args.contains("--background") {
        exit(0)
    } else {
        cmd = "toggle_voice"
    }
    DistributedNotificationCenter.default().postNotificationName(
        kAdaCommandNotification,
        object: cmd,
        userInfo: nil,
        deliverImmediately: true
    )
    // Allow IPC delivery before exiting helper process
    RunLoop.current.run(until: Date().addingTimeInterval(0.08))
    exit(0)
}

let startBg = args.contains("--background")
var initialAction: String? = nil
if let idx = args.firstIndex(of: "--action"), idx + 1 < args.count {
    initialAction = args[idx + 1]
}

let app = NSApplication.shared
app.setActivationPolicy(.accessory)
let controller = AdaAppController(startInBackground: startBg, initialAction: initialAction)
app.delegate = controller
app.run()
