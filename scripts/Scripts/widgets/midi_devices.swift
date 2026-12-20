import CoreMIDI
import Foundation

var devices: [String] = []
let count = MIDIGetNumberOfSources()
for i in 0..<count {
    let endpoint = MIDIGetSource(i)
    var prop: Unmanaged<CFString>?
    let status = MIDIObjectGetStringProperty(endpoint, kMIDIPropertyDisplayName, &prop)
    if status == noErr, let str = prop?.takeRetainedValue() as String? {
        let trimmed = str.trimmingCharacters(in: .whitespacesAndNewlines)
        if !trimmed.isEmpty && !devices.contains(trimmed) {
            devices.append(trimmed)
        }
    }
}

if let data = try? JSONSerialization.data(withJSONObject: devices, options: []),
   let out = String(data: data, encoding: .utf8) {
    print(out)
} else {
    print("[]")
}
