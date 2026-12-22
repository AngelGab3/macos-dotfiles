import AppKit
import AVFoundation
import AudioToolbox
import CoreAudio
import Foundation

// MARK: - Paths & Constants

let homeDir = FileManager.default.homeDirectoryForCurrentUser
let configURL = homeDir.appendingPathComponent(".config/sequoia-widgets/audio_eq.json")
let cacheDirURL = homeDir.appendingPathComponent(".cache/sequoia-widgets")
let pidURL = cacheDirURL.appendingPathComponent("audio_eq.pid")
let statusURL = cacheDirURL.appendingPathComponent("audio_eq_status.json")
let logURL = cacheDirURL.appendingPathComponent("audio_eq.log")
let eqFrequencies: [Float] = [64, 125, 250, 500, 1000, 2000, 4000, 8000]
let blackHoleName = "BlackHole 2ch"

func logMsg(_ msg: String) {
    try? FileManager.default.createDirectory(at: cacheDirURL, withIntermediateDirectories: true)
    let ts = ISO8601DateFormatter().string(from: Date())
    let line = "[\(ts)] \(msg)\n"
    guard let data = line.data(using: .utf8) else { return }
    if let fh = try? FileHandle(forWritingTo: logURL) {
        fh.seekToEndOfFile()
        fh.write(data)
        try? fh.close()
    } else {
        try? data.write(to: logURL)
    }
}

func setConfigEnabledFalse() {
    guard let data = try? Data(contentsOf: configURL),
          var obj = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any] else {
        return
    }
    obj["enabled"] = false
    if let out = try? JSONSerialization.data(withJSONObject: obj, options: [.prettyPrinted]) {
        try? out.write(to: configURL, options: .atomic)
    }
}

// MARK: - Config & Status Models

struct EQConfig: Codable {
    var enabled: Bool
    var preset: String
    var bands: [Double]
    var custom1: [Double]
    var custom2: [Double]
    var target_output: String
}

func loadConfig() -> EQConfig? {
    guard let data = try? Data(contentsOf: configURL) else { return nil }
    return try? JSONDecoder().decode(EQConfig.self, from: data)
}

func configMTime() -> Date? {
    let attrs = try? FileManager.default.attributesOfItem(atPath: configURL.path)
    return attrs?[.modificationDate] as? Date
}

func writeStatus(
    running: Bool,
    micAuthorized: Bool,
    micDenied: Bool,
    captureSR: Double,
    outputSR: Double = 0,
    targetOutput: String,
    inputPeak: Float,
    outputFrames: Int64,
    fillFrames: Int = 0,
    underruns: Int64 = 0,
    error: String = ""
) {
    try? FileManager.default.createDirectory(at: cacheDirURL, withIntermediateDirectories: true)
    let dict: [String: Any] = [
        "running": running,
        "mic_authorized": micAuthorized,
        "mic_denied": micDenied,
        "capture_sr": captureSR,
        "output_sr": outputSR,
        "target_output": targetOutput,
        "input_peak": Double((inputPeak * 10000).rounded() / 10000),
        "output_frames": outputFrames,
        "fill_frames": fillFrames,
        "underruns": underruns,
        "error": error,
        "updated_at": Date().timeIntervalSince1970,
    ]
    if let data = try? JSONSerialization.data(withJSONObject: dict, options: [.prettyPrinted]) {
        try? data.write(to: statusURL, options: .atomic)
    }
}

func checkMicPermission() -> (authorized: Bool, denied: Bool) {
    let status = AVCaptureDevice.authorizationStatus(for: .audio)
    switch status {
    case .authorized:
        return (true, false)
    case .denied, .restricted:
        return (false, true)
    case .notDetermined:
        let sem = DispatchSemaphore(value: 0)
        var granted = false
        AVCaptureDevice.requestAccess(for: .audio) { ok in
            granted = ok
            sem.signal()
        }
        _ = sem.wait(timeout: .now() + 15.0)
        return (granted, !granted)
    @unknown default:
        return (false, false)
    }
}

// MARK: - CoreAudio Helpers

struct AudioDevInfo: Codable {
    let id: UInt32
    let name: String
    let hasInput: Bool
    let hasOutput: Bool
    let sampleRate: Double
}

func getAllAudioDevices() -> [AudioDevInfo] {
    var propAddr = AudioObjectPropertyAddress(
        mSelector: kAudioHardwarePropertyDevices,
        mScope: kAudioObjectPropertyScopeGlobal,
        mElement: kAudioObjectPropertyElementMain
    )
    var dataSize: UInt32 = 0
    guard AudioObjectGetPropertyDataSize(
        AudioObjectID(kAudioObjectSystemObject), &propAddr, 0, nil, &dataSize
    ) == noErr else { return [] }

    let count = Int(dataSize) / MemoryLayout<AudioDeviceID>.size
    var devIDs = [AudioDeviceID](repeating: 0, count: count)
    guard AudioObjectGetPropertyData(
        AudioObjectID(kAudioObjectSystemObject), &propAddr, 0, nil, &dataSize, &devIDs
    ) == noErr else { return [] }

    var result: [AudioDevInfo] = []
    for devID in devIDs {
        let name = getDeviceName(devID) ?? ""
        if name.isEmpty { continue }
        let hasIn = deviceChannelCount(devID, scope: kAudioDevicePropertyScopeInput) > 0
        let hasOut = deviceChannelCount(devID, scope: kAudioDevicePropertyScopeOutput) > 0
        let sr = getDeviceSampleRate(devID)
        result.append(AudioDevInfo(id: devID, name: name, hasInput: hasIn, hasOutput: hasOut, sampleRate: sr))
    }
    return result
}

func getDeviceName(_ devID: AudioDeviceID) -> String? {
    var propAddr = AudioObjectPropertyAddress(
        mSelector: kAudioObjectPropertyName,
        mScope: kAudioObjectPropertyScopeGlobal,
        mElement: kAudioObjectPropertyElementMain
    )
    var cfName: Unmanaged<CFString>?
    var size = UInt32(MemoryLayout<Unmanaged<CFString>?>.size)
    let status = AudioObjectGetPropertyData(devID, &propAddr, 0, nil, &size, &cfName)
    guard status == noErr, let str = cfName?.takeRetainedValue() as String? else { return nil }
    return str
}

func deviceChannelCount(_ devID: AudioDeviceID, scope: AudioObjectPropertyScope) -> Int {
    var propAddr = AudioObjectPropertyAddress(
        mSelector: kAudioDevicePropertyStreamConfiguration,
        mScope: scope,
        mElement: kAudioObjectPropertyElementMain
    )
    var size: UInt32 = 0
    guard AudioObjectGetPropertyDataSize(devID, &propAddr, 0, nil, &size) == noErr, size > 0 else {
        return 0
    }
    let ptr = UnsafeMutableRawPointer.allocate(byteCount: Int(size), alignment: MemoryLayout<AudioBufferList>.alignment)
    defer { ptr.deallocate() }
    guard AudioObjectGetPropertyData(devID, &propAddr, 0, nil, &size, ptr) == noErr else {
        return 0
    }
    let list = UnsafeMutableAudioBufferListPointer(ptr.assumingMemoryBound(to: AudioBufferList.self))
    return list.reduce(0) { $0 + Int($1.mNumberChannels) }
}

func getDeviceSampleRate(_ devID: AudioDeviceID) -> Double {
    var propAddr = AudioObjectPropertyAddress(
        mSelector: kAudioDevicePropertyNominalSampleRate,
        mScope: kAudioObjectPropertyScopeGlobal,
        mElement: kAudioObjectPropertyElementMain
    )
    var sr: Float64 = 48000
    var size = UInt32(MemoryLayout<Float64>.size)
    if AudioObjectGetPropertyData(devID, &propAddr, 0, nil, &size, &sr) == noErr, sr > 0 {
        return sr
    }
    return 48000
}

@discardableResult
func setDeviceSampleRate(_ devID: AudioDeviceID, sampleRate: Double) -> Bool {
    var propAddr = AudioObjectPropertyAddress(
        mSelector: kAudioDevicePropertyNominalSampleRate,
        mScope: kAudioObjectPropertyScopeGlobal,
        mElement: kAudioObjectPropertyElementMain
    )
    var settable: DarwinBoolean = false
    guard AudioObjectIsPropertySettable(devID, &propAddr, &settable) == noErr, settable.boolValue else {
        return false
    }
    var sr: Float64 = sampleRate
    let size = UInt32(MemoryLayout<Float64>.size)
    return AudioObjectSetPropertyData(devID, &propAddr, 0, nil, size, &sr) == noErr
}

func getDeviceInputFormat(_ devID: AudioDeviceID) -> AudioStreamBasicDescription? {
    var propAddr = AudioObjectPropertyAddress(
        mSelector: kAudioDevicePropertyStreamFormat,
        mScope: kAudioDevicePropertyScopeInput,
        mElement: 0
    )
    var asbd = AudioStreamBasicDescription()
    var size = UInt32(MemoryLayout<AudioStreamBasicDescription>.size)
    guard AudioObjectGetPropertyData(devID, &propAddr, 0, nil, &size, &asbd) == noErr else {
        return nil
    }
    return asbd
}

func getDefaultOutputDevice() -> AudioDeviceID {
    var propAddr = AudioObjectPropertyAddress(
        mSelector: kAudioHardwarePropertyDefaultOutputDevice,
        mScope: kAudioObjectPropertyScopeGlobal,
        mElement: kAudioObjectPropertyElementMain
    )
    var devID: AudioDeviceID = kAudioObjectUnknown
    var size = UInt32(MemoryLayout<AudioDeviceID>.size)
    AudioObjectGetPropertyData(AudioObjectID(kAudioObjectSystemObject), &propAddr, 0, nil, &size, &devID)
    return devID
}

@discardableResult
func setDefaultOutputDevice(_ devID: AudioDeviceID) -> Bool {
    var propAddr = AudioObjectPropertyAddress(
        mSelector: kAudioHardwarePropertyDefaultOutputDevice,
        mScope: kAudioObjectPropertyScopeGlobal,
        mElement: kAudioObjectPropertyElementMain
    )
    var mutableID = devID
    let size = UInt32(MemoryLayout<AudioDeviceID>.size)
    return AudioObjectSetPropertyData(
        AudioObjectID(kAudioObjectSystemObject), &propAddr, 0, nil, size, &mutableID
    ) == noErr
}

func getDeviceVolume(_ devID: AudioDeviceID) -> Float {
    let channels: [UInt32] = [0, 1, 2]
    for ch in channels {
        var propAddr = AudioObjectPropertyAddress(
            mSelector: kAudioDevicePropertyVolumeScalar,
            mScope: kAudioDevicePropertyScopeOutput,
            mElement: ch
        )
        if AudioObjectHasProperty(devID, &propAddr) {
            var vol: Float32 = 1.0
            var size = UInt32(MemoryLayout<Float32>.size)
            if AudioObjectGetPropertyData(devID, &propAddr, 0, nil, &size, &vol) == noErr {
                return max(0.0, min(1.0, vol))
            }
        }
    }
    return 1.0
}

func getDeviceMute(_ devID: AudioDeviceID) -> Bool {
    for ch: UInt32 in [0, 1] {
        var propAddr = AudioObjectPropertyAddress(
            mSelector: kAudioDevicePropertyMute,
            mScope: kAudioDevicePropertyScopeOutput,
            mElement: ch
        )
        if AudioObjectHasProperty(devID, &propAddr) {
            var muted: UInt32 = 0
            var size = UInt32(MemoryLayout<UInt32>.size)
            if AudioObjectGetPropertyData(devID, &propAddr, 0, nil, &size, &muted) == noErr {
                return muted != 0
            }
        }
    }
    return false
}

func bindAudioUnitToDevice(_ unit: AudioUnit, deviceID: AudioDeviceID) -> OSStatus {
    var dev = deviceID
    return AudioUnitSetProperty(
        unit,
        kAudioOutputUnitProperty_CurrentDevice,
        kAudioUnitScope_Global,
        0,
        &dev,
        UInt32(MemoryLayout<AudioDeviceID>.size)
    )
}

func findPhysicalOutput(preferredName: String, devices: [AudioDevInfo]) -> AudioDevInfo? {
    let physical = devices.filter {
        $0.hasOutput &&
        $0.name != blackHoleName &&
        !$0.name.contains("Microsoft Teams") &&
        !$0.name.contains("ZoomAudioDevice") &&
        !$0.name.contains("ParrotAudio")
    }
    if !preferredName.isEmpty, let exact = physical.first(where: { $0.name == preferredName }) {
        return exact
    }
    let currentID = getDefaultOutputDevice()
    if let cur = physical.first(where: { $0.id == currentID }) {
        return cur
    }
    if let mb = physical.first(where: {
        $0.name.contains("MacBook") || $0.name.contains("Bocinas") || $0.name.contains("Speakers")
    }) {
        return mb
    }
    return physical.first
}

// MARK: - Lock-Protected Jitter-Buffered Stereo Float32 Ring Buffer

final class StereoRingBuffer {
    private let capacityFrames: Int = 32768
    private let mask: Int = 32767
    private let targetFill: Int = 2560   // ~58ms cushion at 44.1 kHz
    private let lowWater: Int = 1024     // ~23ms
    private let highWater: Int = 4608    // ~104ms
    private let maxFill: Int = 12288     // hard overflow trim threshold

    private var left: [Float]
    private var right: [Float]
    private var readIndex: Int = 0
    private var writeIndex: Int = 0
    private var count: Int = 0
    private var priming: Bool = true
    private var fadeInRemaining: Int = 0
    private let fadeFrames: Int = 64
    private var lastL: Float = 0.0
    private var lastR: Float = 0.0
    private var lock = os_unfair_lock()

    private(set) var maxPeak: Float = 0.0
    private(set) var framesWritten: Int64 = 0
    private(set) var framesRead: Int64 = 0
    private(set) var underrunCount: Int64 = 0

    init() {
        self.left = [Float](repeating: 0, count: 32768)
        self.right = [Float](repeating: 0, count: 32768)
    }

    func reset() {
        os_unfair_lock_lock(&lock)
        readIndex = 0
        writeIndex = 0
        count = 0
        priming = true
        fadeInRemaining = 0
        lastL = 0.0
        lastR = 0.0
        os_unfair_lock_unlock(&lock)
    }

    func writeInterleavedFloat32(_ ptr: UnsafePointer<Float>, channels: Int, frameCount: Int) {
        if frameCount <= 0 || channels <= 0 { return }
        os_unfair_lock_lock(&lock)
        var localPeak: Float = 0.0
        for i in 0..<frameCount {
            let l = ptr[i * channels]
            let r = channels > 1 ? ptr[i * channels + 1] : l
            let a = max(abs(l), abs(r))
            if a > localPeak { localPeak = a }
            if count == capacityFrames {
                readIndex = (readIndex + 1) & mask
                count -= 1
            }
            left[writeIndex] = l
            right[writeIndex] = r
            writeIndex = (writeIndex + 1) & mask
            count += 1
        }
        framesWritten += Int64(frameCount)
        if localPeak > maxPeak { maxPeak = localPeak }
        os_unfair_lock_unlock(&lock)
    }

    func writeNonInterleavedFloat32(leftPtr: UnsafePointer<Float>, rightPtr: UnsafePointer<Float>?, frameCount: Int) {
        if frameCount <= 0 { return }
        os_unfair_lock_lock(&lock)
        var localPeak: Float = 0.0
        for i in 0..<frameCount {
            let l = leftPtr[i]
            let r = rightPtr != nil ? rightPtr![i] : l
            let a = max(abs(l), abs(r))
            if a > localPeak { localPeak = a }
            if count == capacityFrames {
                readIndex = (readIndex + 1) & mask
                count -= 1
            }
            left[writeIndex] = l
            right[writeIndex] = r
            writeIndex = (writeIndex + 1) & mask
            count += 1
        }
        framesWritten += Int64(frameCount)
        if localPeak > maxPeak { maxPeak = localPeak }
        os_unfair_lock_unlock(&lock)
    }

    func read(leftOut: UnsafeMutablePointer<Float>, rightOut: UnsafeMutablePointer<Float>, frameCount: Int) {
        os_unfair_lock_lock(&lock)
        framesRead += Int64(frameCount)

        if priming {
            if count >= targetFill {
                priming = false
                fadeInRemaining = fadeFrames
            } else {
                for i in 0..<frameCount {
                    leftOut[i] = 0
                    rightOut[i] = 0
                }
                os_unfair_lock_unlock(&lock)
                return
            }
        }

        // Hard trim if way ahead (e.g. after sleep/wake)
        if count > maxFill {
            let drop = count - targetFill
            readIndex = (readIndex + drop) & mask
            count -= drop
        }

        // Gentle clock-drift stabilization (+/- 1 frame per callback)
        let driftSkipOne = count > highWater
        let driftDupOne = count < lowWater && count > 0

        for i in 0..<frameCount {
            if count == 0 {
                underrunCount += 1
                priming = true
                let fl = lastL
                let fr = lastR
                let rem = frameCount - i
                let ramp = min(rem, fadeFrames)
                for j in 0..<ramp {
                    let g = Float(ramp - j) / Float(ramp)
                    leftOut[i + j] = fl * g
                    rightOut[i + j] = fr * g
                }
                if i + ramp < frameCount {
                    for k in (i + ramp)..<frameCount {
                        leftOut[k] = 0
                        rightOut[k] = 0
                    }
                }
                lastL = 0
                lastR = 0
                os_unfair_lock_unlock(&lock)
                return
            }

            var l = left[readIndex]
            var r = right[readIndex]
            if driftDupOne && i == 0 {
                // Repeat 1 sample to gently refill towards targetFill
                l = (l + lastL) * 0.5
                r = (r + lastR) * 0.5
            } else {
                readIndex = (readIndex + 1) & mask
                count -= 1
                if driftSkipOne && i == 0 && count > 0 {
                    readIndex = (readIndex + 1) & mask
                    count -= 1
                }
            }

            if fadeInRemaining > 0 {
                let g = Float(fadeFrames - fadeInRemaining + 1) / Float(fadeFrames)
                l *= g
                r *= g
                fadeInRemaining -= 1
            }

            leftOut[i] = l
            rightOut[i] = r
            lastL = l
            lastR = r
        }
        os_unfair_lock_unlock(&lock)
    }

    func readInterleaved(out: UnsafeMutablePointer<Float>, frameCount: Int) {
        os_unfair_lock_lock(&lock)
        framesRead += Int64(frameCount)

        if priming {
            if count >= targetFill {
                priming = false
                fadeInRemaining = fadeFrames
            } else {
                for i in 0..<(frameCount * 2) { out[i] = 0 }
                os_unfair_lock_unlock(&lock)
                return
            }
        }

        if count > maxFill {
            let drop = count - targetFill
            readIndex = (readIndex + drop) & mask
            count -= drop
        }

        let driftSkipOne = count > highWater
        let driftDupOne = count < lowWater && count > 0

        for i in 0..<frameCount {
            if count == 0 {
                underrunCount += 1
                priming = true
                for k in i..<frameCount {
                    out[k * 2] = 0
                    out[k * 2 + 1] = 0
                }
                lastL = 0
                lastR = 0
                os_unfair_lock_unlock(&lock)
                return
            }
            var l = left[readIndex]
            var r = right[readIndex]
            if driftDupOne && i == 0 {
                l = (l + lastL) * 0.5
                r = (r + lastR) * 0.5
            } else {
                readIndex = (readIndex + 1) & mask
                count -= 1
                if driftSkipOne && i == 0 && count > 0 {
                    readIndex = (readIndex + 1) & mask
                    count -= 1
                }
            }
            if fadeInRemaining > 0 {
                let g = Float(fadeFrames - fadeInRemaining + 1) / Float(fadeFrames)
                l *= g
                r *= g
                fadeInRemaining -= 1
            }
            out[i * 2] = l
            out[i * 2 + 1] = r
            lastL = l
            lastR = r
        }
        os_unfair_lock_unlock(&lock)
    }

    func snapshot() -> (peak: Float, written: Int64, read: Int64, fill: Int, underruns: Int64) {
        os_unfair_lock_lock(&lock)
        let s = (maxPeak, framesWritten, framesRead, count, underrunCount)
        os_unfair_lock_unlock(&lock)
        return s
    }

    func snapshotPeakAndFrames() -> (peak: Float, frames: Int64) {
        os_unfair_lock_lock(&lock)
        let p = maxPeak
        let f = framesWritten
        os_unfair_lock_unlock(&lock)
        return (p, f)
    }
}

// MARK: - CoreAudio IOProc Callback

private func blackHoleIOProc(
    inDevice: AudioObjectID,
    inNow: UnsafePointer<AudioTimeStamp>,
    inInputData: UnsafePointer<AudioBufferList>,
    inInputTime: UnsafePointer<AudioTimeStamp>,
    outOutputData: UnsafeMutablePointer<AudioBufferList>,
    inOutputTime: UnsafePointer<AudioTimeStamp>,
    inClientData: UnsafeMutableRawPointer?
) -> OSStatus {
    guard let clientData = inClientData else { return noErr }
    let daemon = Unmanaged<GlobalEQDaemon>.fromOpaque(clientData).takeUnretainedValue()
    daemon.handleCapturedInput(inInputData)
    return noErr
}

// MARK: - Global EQ Engine Daemon

final class GlobalEQDaemon {
    private let blackHoleID: AudioDeviceID
    private var targetOutputID: AudioDeviceID
    private var targetOutputName: String
    private let savedOriginalOutputID: AudioDeviceID
    private let ringBuffer = StereoRingBuffer()

    private var ioProcID: AudioDeviceIOProcID?
    private var captureRunning = false
    private var captureFormat: AVAudioFormat?
    private var captureSampleRate: Double = 48000
    private var outputSampleRate: Double = 44100

    private var playbackEngine: AVAudioEngine?
    private var eqNode: AVAudioUnitEQ?
    private var sourceNode: AVAudioSourceNode?
    private var configObserver: NSObjectProtocol?
    private var isRestartingPlayback = false

    private var lastConfigMTime: Date?
    private var lastStatusWrite: TimeInterval = 0
    private var isStopping = false
    private var pollTimer: DispatchSourceTimer?
    private var volumeListenersInstalled = false
    private var listenerAddresses: [AudioObjectPropertyAddress] = []
    private var listenerBlocks: [AudioObjectPropertyListenerBlock] = []

    private var micAuthorized = true
    private var micDenied = false
    private var lastError = ""
    private var blackHoleScalesItsOwnSamples = true

    init(blackHoleID: AudioDeviceID, targetOutput: AudioDevInfo, savedOriginalID: AudioDeviceID) {
        self.blackHoleID = blackHoleID
        self.targetOutputID = targetOutput.id
        self.targetOutputName = targetOutput.name
        self.savedOriginalOutputID = savedOriginalID
    }

    func handleCapturedInput(_ bufferListPtr: UnsafePointer<AudioBufferList>) {
        let abl = UnsafeMutableAudioBufferListPointer(UnsafeMutablePointer(mutating: bufferListPtr))
        if abl.count == 0 { return }

        if abl.count >= 2 {
            guard let lPtr = abl[0].mData?.assumingMemoryBound(to: Float.self) else { return }
            let rPtr = abl[1].mData?.assumingMemoryBound(to: Float.self)
            let frames = Int(abl[0].mDataByteSize) / MemoryLayout<Float>.size
            ringBuffer.writeNonInterleavedFloat32(leftPtr: lPtr, rightPtr: rPtr, frameCount: frames)
        } else {
            let buf = abl[0]
            let ch = max(1, Int(buf.mNumberChannels))
            guard let ptr = buf.mData?.assumingMemoryBound(to: Float.self) else { return }
            let frames = Int(buf.mDataByteSize) / (MemoryLayout<Float>.size * ch)
            ringBuffer.writeInterleavedFloat32(ptr, channels: ch, frameCount: frames)
        }
    }

    func applyBands(_ bands: [Double]) {
        guard let eq = eqNode else { return }
        for i in 0..<min(8, bands.count) {
            let clamped = Float(max(-12.0, min(12.0, bands[i])))
            eq.bands[i].gain = clamped
        }
    }

    func startCapture() throws -> AVAudioFormat {
        let asbd = getDeviceInputFormat(blackHoleID)
        let sr = (asbd?.mSampleRate ?? 0) > 0 ? asbd!.mSampleRate : getDeviceSampleRate(blackHoleID)
        captureSampleRate = sr

        guard let fmt = AVAudioFormat(
            commonFormat: .pcmFormatFloat32,
            sampleRate: sr,
            channels: 2,
            interleaved: false
        ) else {
            throw NSError(domain: "GlobalEQ", code: 2, userInfo: [NSLocalizedDescriptionKey: "Invalid capture format"])
        }

        var procID: AudioDeviceIOProcID?
        let selfPtr = Unmanaged.passUnretained(self).toOpaque()
        let createSt = AudioDeviceCreateIOProcID(blackHoleID, blackHoleIOProc, selfPtr, &procID)
        guard createSt == noErr, let validProcID = procID else {
            throw NSError(
                domain: "GlobalEQ",
                code: Int(createSt),
                userInfo: [NSLocalizedDescriptionKey: "AudioDeviceCreateIOProcID failed (\(createSt))"]
            )
        }

        let startSt = AudioDeviceStart(blackHoleID, validProcID)
        guard startSt == noErr else {
            AudioDeviceDestroyIOProcID(blackHoleID, validProcID)
            throw NSError(
                domain: "GlobalEQ",
                code: Int(startSt),
                userInfo: [NSLocalizedDescriptionKey: "AudioDeviceStart failed (\(startSt))"]
            )
        }

        ioProcID = validProcID
        captureRunning = true
        captureFormat = fmt
        return fmt
    }

    func stopCapture() {
        if let procID = ioProcID {
            if captureRunning {
                AudioDeviceStop(blackHoleID, procID)
                captureRunning = false
            }
            AudioDeviceDestroyIOProcID(blackHoleID, procID)
            ioProcID = nil
        }
    }

    func startPlayback(format: AVAudioFormat, bands: [Double]) throws {
        stopPlaybackOnly()
        ringBuffer.reset()

        let play = AVAudioEngine()
        let outNode = play.outputNode
        guard let outUnit = outNode.audioUnit else {
            throw NSError(domain: "GlobalEQ", code: 3, userInfo: [NSLocalizedDescriptionKey: "No output AudioUnit"])
        }
        let status = bindAudioUnitToDevice(outUnit, deviceID: targetOutputID)
        guard status == noErr else {
            throw NSError(
                domain: "GlobalEQ",
                code: Int(status),
                userInfo: [NSLocalizedDescriptionKey: "Failed to bind output \(targetOutputName) (\(status))"]
            )
        }

        let eq = AVAudioUnitEQ(numberOfBands: 8)
        for i in 0..<8 {
            let b = eq.bands[i]
            b.filterType = .parametric
            b.frequency = eqFrequencies[i]
            b.bandwidth = 1.0
            b.gain = i < bands.count ? Float(max(-12.0, min(12.0, bands[i]))) : 0.0
            b.bypass = false
        }
        eq.globalGain = 0.0

        let rb = ringBuffer
        let src = AVAudioSourceNode(format: format) { _, _, frameCount, audioBufferList -> OSStatus in
            let abl = UnsafeMutableAudioBufferListPointer(audioBufferList)
            let frames = Int(frameCount)
            if abl.count >= 2,
               let lData = abl[0].mData?.assumingMemoryBound(to: Float.self),
               let rData = abl[1].mData?.assumingMemoryBound(to: Float.self) {
                rb.read(leftOut: lData, rightOut: rData, frameCount: frames)
            } else if abl.count == 1,
                      let data = abl[0].mData?.assumingMemoryBound(to: Float.self) {
                rb.readInterleaved(out: data, frameCount: frames)
            }
            return noErr
        }

        play.attach(src)
        play.attach(eq)
        play.connect(src, to: eq, format: format)
        play.connect(eq, to: play.mainMixerNode, format: format)
        play.connect(play.mainMixerNode, to: outNode, format: nil)

        // Single-layer volume mirroring ONLY on mainMixerNode (never double-attenuate physical device)
        let muted = getDeviceMute(blackHoleID)
        let vol = getDeviceVolume(blackHoleID)
        play.mainMixerNode.outputVolume = (blackHoleScalesItsOwnSamples || muted) ? (muted ? 0.0 : 1.0) : vol

        configObserver = NotificationCenter.default.addObserver(
            forName: .AVAudioEngineConfigurationChange,
            object: play,
            queue: .main
        ) { [weak self] _ in
            self?.handlePlaybackConfigChange()
        }

        play.prepare()
        try play.start()

        playbackEngine = play
        eqNode = eq
        sourceNode = src
    }

    func handlePlaybackConfigChange() {
        if isStopping || isRestartingPlayback { return }
        guard let fmt = captureFormat else { return }
        isRestartingPlayback = true
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.2) { [weak self] in
            guard let self = self, !self.isStopping else { return }
            defer { self.isRestartingPlayback = false }
            let devices = getAllAudioDevices()
            let engineHealthy = (self.playbackEngine?.isRunning == true)
            let currentTargetStillExists = devices.contains(where: { $0.id == self.targetOutputID && $0.hasOutput })
            if engineHealthy && currentTargetStillExists {
                return
            }
            let cfg = loadConfig()
            let preferred = cfg?.target_output ?? self.targetOutputName
            if let resolved = findPhysicalOutput(preferredName: preferred, devices: devices) {
                self.targetOutputID = resolved.id
                self.targetOutputName = resolved.name
                self.outputSampleRate = getDeviceSampleRate(resolved.id)
                do {
                    try self.startPlayback(format: fmt, bands: cfg?.bands ?? [Double](repeating: 0, count: 8))
                    self.lastError = ""
                } catch {
                    self.lastError = error.localizedDescription
                    logMsg("GlobalEQ config-change restart error: \(error.localizedDescription)")
                }
            }
        }
    }

    func stopPlaybackOnly() {
        if let obs = configObserver {
            NotificationCenter.default.removeObserver(obs)
            configObserver = nil
        }
        if let p = playbackEngine {
            p.stop()
        }
        playbackEngine = nil
        eqNode = nil
        sourceNode = nil
    }

    func syncVolumeFromBlackHole() {
        let muted = getDeviceMute(blackHoleID)
        if blackHoleScalesItsOwnSamples {
            playbackEngine?.mainMixerNode.outputVolume = muted ? 0.0 : 1.0
        } else {
            let vol = getDeviceVolume(blackHoleID)
            playbackEngine?.mainMixerNode.outputVolume = muted ? 0.0 : vol
        }
    }

    func installVolumeListeners() {
        if volumeListenersInstalled { return }
        volumeListenersInstalled = true
        let selectors: [AudioObjectPropertySelector] = [
            kAudioDevicePropertyVolumeScalar,
            kAudioDevicePropertyMute,
        ]
        for sel in selectors {
            for ch: UInt32 in [0, 1, 2] {
                var addr = AudioObjectPropertyAddress(
                    mSelector: sel,
                    mScope: kAudioDevicePropertyScopeOutput,
                    mElement: ch
                )
                if !AudioObjectHasProperty(blackHoleID, &addr) { continue }
                let block: AudioObjectPropertyListenerBlock = { [weak self] _, _ in
                    self?.syncVolumeFromBlackHole()
                }
                if AudioObjectAddPropertyListenerBlock(blackHoleID, &addr, DispatchQueue.main, block) == noErr {
                    listenerAddresses.append(addr)
                    listenerBlocks.append(block)
                }
            }
        }
    }

    func removeVolumeListeners() {
        for i in 0..<listenerAddresses.count {
            var addr = listenerAddresses[i]
            AudioObjectRemovePropertyListenerBlock(blackHoleID, &addr, DispatchQueue.main, listenerBlocks[i])
        }
        listenerAddresses.removeAll()
        listenerBlocks.removeAll()
        volumeListenersInstalled = false
    }

    func run() {
        let auth = AVCaptureDevice.authorizationStatus(for: .audio)
        switch auth {
        case .authorized:
            micAuthorized = true
            micDenied = false
            startAudioPipeline()
        case .notDetermined:
            micAuthorized = false
            micDenied = false
            logMsg("Requesting Microphone permission for SequoiaEQ...")
            writeStatus(
                running: false,
                micAuthorized: false,
                micDenied: false,
                captureSR: captureSampleRate,
                targetOutput: targetOutputName,
                inputPeak: 0,
                outputFrames: 0,
                error: ""
            )
            NSApp.activate(ignoringOtherApps: true)
            AVCaptureDevice.requestAccess(for: .audio) { [weak self] granted in
                DispatchQueue.main.async {
                    guard let self = self else { return }
                    if granted {
                        logMsg("Microphone permission granted.")
                        self.micAuthorized = true
                        self.micDenied = false
                        self.startAudioPipeline()
                    } else {
                        logMsg("Microphone permission denied by user.")
                        self.micAuthorized = false
                        self.micDenied = true
                        writeStatus(
                            running: false,
                            micAuthorized: false,
                            micDenied: true,
                            captureSR: self.captureSampleRate,
                            targetOutput: self.targetOutputName,
                            inputPeak: 0,
                            outputFrames: 0,
                            error: "Permiso de micrófono denegado"
                        )
                        setConfigEnabledFalse()
                        exit(0)
                    }
                }
            }
        case .denied, .restricted:
            micAuthorized = false
            micDenied = true
            logMsg("Microphone permission denied/restricted; aborting without changing default output.")
            writeStatus(
                running: false,
                micAuthorized: false,
                micDenied: true,
                captureSR: captureSampleRate,
                targetOutput: targetOutputName,
                inputPeak: 0,
                outputFrames: 0,
                error: "Permiso de micrófono denegado"
            )
            setConfigEnabledFalse()
            exit(0)
        @unknown default:
            logMsg("Unknown microphone permission status; aborting.")
            setConfigEnabledFalse()
            exit(0)
        }
    }

    func startAudioPipeline() {
        let initialCfg = loadConfig()
        let initialBands = initialCfg?.bands ?? [Double](repeating: 0.0, count: 8)
        lastConfigMTime = configMTime()

        do {
            // 1. Match BlackHole sample rate to physical output to avoid uneven resampling jitter
            outputSampleRate = getDeviceSampleRate(targetOutputID)
            let bhCurrentSR = getDeviceSampleRate(blackHoleID)
            if abs(bhCurrentSR - outputSampleRate) > 1.0 {
                if setDeviceSampleRate(blackHoleID, sampleRate: outputSampleRate) {
                    Thread.sleep(forTimeInterval: 0.08)
                }
            }

            // 2. Switch system default output to BlackHole FIRST so CoreAudio settles before playback starts
            setDefaultOutputDevice(blackHoleID)
            Thread.sleep(forTimeInterval: 0.15)

            // 3. Start direct CoreAudio HAL capture on BlackHole 2ch
            let capFmt = try startCapture()

            // 4. Start playback engine bound to real physical output
            try startPlayback(format: capFmt, bands: initialBands)
            installVolumeListeners()

            try? FileManager.default.createDirectory(at: cacheDirURL, withIntermediateDirectories: true)
            try? "\(ProcessInfo.processInfo.processIdentifier)".write(to: pidURL, atomically: true, encoding: .utf8)

            logMsg("GlobalEQ started: BlackHole (\(captureSampleRate) Hz) -> \(targetOutputName) (\(outputSampleRate) Hz)")

            let snap = ringBuffer.snapshot()
            writeStatus(
                running: true,
                micAuthorized: micAuthorized,
                micDenied: micDenied,
                captureSR: captureSampleRate,
                outputSR: outputSampleRate,
                targetOutput: targetOutputName,
                inputPeak: snap.peak,
                outputFrames: snap.read,
                fillFrames: snap.fill,
                underruns: snap.underruns,
                error: ""
            )

            let timer = DispatchSource.makeTimerSource(queue: .main)
            timer.schedule(deadline: .now() + 0.12, repeating: 0.12)
            timer.setEventHandler { [weak self] in
                self?.onTick(captureFormat: capFmt)
            }
            timer.resume()
            pollTimer = timer
        } catch {
            lastError = error.localizedDescription
            logMsg("GlobalEQ error: \(error.localizedDescription)")
            writeStatus(
                running: false,
                micAuthorized: micAuthorized,
                micDenied: micDenied,
                captureSR: captureSampleRate,
                outputSR: outputSampleRate,
                targetOutput: targetOutputName,
                inputPeak: 0,
                outputFrames: 0,
                fillFrames: 0,
                underruns: 0,
                error: error.localizedDescription
            )
            setConfigEnabledFalse()
            restoreAndExit(code: 1)
        }
    }

    func onTick(captureFormat: AVAudioFormat) {
        if isStopping { return }

        // Periodically publish diagnostic status
        let now = Date().timeIntervalSince1970
        if now - lastStatusWrite >= 0.35 {
            lastStatusWrite = now
            let snap = ringBuffer.snapshot()
            writeStatus(
                running: true,
                micAuthorized: micAuthorized,
                micDenied: micDenied,
                captureSR: captureSampleRate,
                outputSR: outputSampleRate,
                targetOutput: targetOutputName,
                inputPeak: snap.peak,
                outputFrames: snap.read,
                fillFrames: snap.fill,
                underruns: snap.underruns,
                error: lastError
            )
        }

        // Check config updates
        let mtime = configMTime()
        if mtime == lastConfigMTime { return }
        lastConfigMTime = mtime

        guard let cfg = loadConfig() else { return }
        if !cfg.enabled {
            restoreAndExit(code: 0)
            return
        }

        applyBands(cfg.bands)

        if !cfg.target_output.isEmpty && cfg.target_output != targetOutputName {
            let devices = getAllAudioDevices()
            if let nextOut = findPhysicalOutput(preferredName: cfg.target_output, devices: devices),
               nextOut.id != targetOutputID {
                targetOutputID = nextOut.id
                targetOutputName = nextOut.name
                do {
                    try startPlayback(format: captureFormat, bands: cfg.bands)
                    lastError = ""
                } catch {
                    lastError = error.localizedDescription
                    fputs("GlobalEQ output switch error: \(error.localizedDescription)\n", stderr)
                }
            }
        }
    }

    func restoreAndExit(code: Int32) {
        if isStopping { return }
        isStopping = true
        pollTimer?.cancel()
        pollTimer = nil
        removeVolumeListeners()

        // Always restore a real physical output device (fallback to speakers if saved device disappeared)
        let devices = getAllAudioDevices()
        if let targetLive = devices.first(where: { $0.id == targetOutputID && $0.hasOutput && $0.name != blackHoleName }) {
            setDefaultOutputDevice(targetLive.id)
        } else if let savedLive = devices.first(where: { $0.id == savedOriginalOutputID && $0.hasOutput && $0.name != blackHoleName }) {
            setDefaultOutputDevice(savedLive.id)
        } else if let fallback = findPhysicalOutput(preferredName: "", devices: devices) {
            setDefaultOutputDevice(fallback.id)
        }

        stopPlaybackOnly()
        stopCapture()

        let snap = ringBuffer.snapshot()
        writeStatus(
            running: false,
            micAuthorized: micAuthorized,
            micDenied: micDenied,
            captureSR: captureSampleRate,
            outputSR: outputSampleRate,
            targetOutput: targetOutputName,
            inputPeak: snap.peak,
            outputFrames: snap.read,
            fillFrames: snap.fill,
            underruns: snap.underruns,
            error: lastError
        )

        if let pidStr = try? String(contentsOf: pidURL, encoding: .utf8).trimmingCharacters(in: .whitespacesAndNewlines),
           pidStr == "\(ProcessInfo.processInfo.processIdentifier)" {
            try? FileManager.default.removeItem(at: pidURL)
        }
        exit(code)
    }

    func runLoopbackTest(duration: TimeInterval = 1.2) -> (frames: Int64, peak: Float) {
        _ = checkMicPermission()
        do {
            _ = try startCapture()
            Thread.sleep(forTimeInterval: duration)
            stopCapture()
            let snap = ringBuffer.snapshotPeakAndFrames()
            return (frames: snap.frames, peak: snap.peak)
        } catch {
            fputs("Loopback test error: \(error.localizedDescription)\n", stderr)
            return (0, 0)
        }
    }
}

// MARK: - Entrypoint

if CommandLine.arguments.contains("--check") {
    let devices = getAllAudioDevices()
    let bh = devices.first(where: { $0.name == blackHoleName })
    let defID = getDefaultOutputDevice()
    let defName = getDeviceName(defID) ?? ""
    let eq = AVAudioUnitEQ(numberOfBands: 8)
    let out: [String: Any] = [
        "eq_ok": eq.bands.count == 8,
        "blackhole_id": bh?.id ?? 0,
        "blackhole_installed": bh != nil,
        "default_output": defName,
        "outputs": devices.filter { $0.hasOutput }.map { $0.name },
        "inputs": devices.filter { $0.hasInput }.map { $0.name },
    ]
    if let data = try? JSONSerialization.data(withJSONObject: out, options: []),
       let str = String(data: data, encoding: .utf8) {
        print(str)
    } else {
        print("{\"eq_ok\":false}")
    }
    exit(0)
}

if CommandLine.arguments.contains("--loopback-test") {
    let allDevs = getAllAudioDevices()
    guard let bhDev = allDevs.first(where: { $0.name == blackHoleName }),
          let targetOut = findPhysicalOutput(preferredName: "", devices: allDevs) else {
        fputs("BlackHole 2ch or physical output missing\n", stderr)
        exit(2)
    }
    let testDaemon = GlobalEQDaemon(blackHoleID: bhDev.id, targetOutput: targetOut, savedOriginalID: targetOut.id)
    let res = testDaemon.runLoopbackTest(duration: 1.2)
    print("{\"frames\":\(res.frames),\"peak\":\(Double((res.peak * 10000).rounded() / 10000))}")
    exit(0)
}

let allDevs = getAllAudioDevices()
guard let bhDev = allDevs.first(where: { $0.name == blackHoleName }) else {
    fputs("BlackHole 2ch is not installed\n", stderr)
    exit(2)
}

let cfg = loadConfig()
let currentDefaultID = getDefaultOutputDevice()
guard let targetOut = findPhysicalOutput(preferredName: cfg?.target_output ?? "", devices: allDevs) else {
    fputs("No physical audio output device found\n", stderr)
    exit(3)
}

let daemon = GlobalEQDaemon(
    blackHoleID: bhDev.id,
    targetOutput: targetOut,
    savedOriginalID: currentDefaultID != bhDev.id ? currentDefaultID : targetOut.id
)

signal(SIGTERM, SIG_IGN)
signal(SIGINT, SIG_IGN)

let termSrc = DispatchSource.makeSignalSource(signal: SIGTERM, queue: .main)
termSrc.setEventHandler { daemon.restoreAndExit(code: 0) }
termSrc.resume()

let intSrc = DispatchSource.makeSignalSource(signal: SIGINT, queue: .main)
intSrc.setEventHandler { daemon.restoreAndExit(code: 0) }
intSrc.resume()

let app = NSApplication.shared
app.setActivationPolicy(.accessory)

daemon.run()
app.run()
