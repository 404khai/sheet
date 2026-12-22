// Isolate a single window even if another app covers it. No screen fallback.
import AppKit
import AVFoundation
import Foundation
import ScreenCaptureKit

private func message(_ text: String) {
    FileHandle.standardError.write(Data((text + "\n").utf8))
}

private struct Candidate: Encodable {
    let id: UInt32
    let pid: Int32
    let title: String
}

// ScreenCaptureKit can report a Stage Manager thumbnail as on screen.
// Treat a thumbnail, an off-screen window and a lost identity as unavailable.
// A still image by itself is never a sign of failure.
struct WindowAvailability {
    static func usable(onScreen: Bool, width: CGFloat, height: CGFloat) -> Bool {
        onScreen && width.isFinite && height.isFinite && width >= 480 && height >= 300
    }

    private var unavailableSince: TimeInterval?
    mutating func lost(usable: Bool, now: TimeInterval) -> Bool {
        if usable {
            unavailableSince = nil
            return false
        }
        if let since = unavailableSince { return now - since >= 2 }
        unavailableSince = now
        return false
    }
}

@available(macOS 15.0, *)
private func usableWindow(_ window: SCWindow?) -> Bool {
    guard let window else { return false }
    return WindowAvailability.usable(onScreen: window.isOnScreen,
        width: window.frame.width, height: window.frame.height)
}

@available(macOS 15.0, *)
@MainActor private func selectedWindow(_ id: UInt32, _ pid: Int32, _ bundle: String) async -> SCWindow? {
    let content = try? await SCShareableContent.excludingDesktopWindows(true, onScreenWindowsOnly: false)
    return content?.windows.first {
        $0.windowID == id && $0.windowLayer == 0 && $0.owningApplication?.processID == pid &&
            $0.owningApplication?.bundleIdentifier == bundle
    }
}

// Recorder callbacks and screen samples can arrive in either order. An idle
// window may emit only a single frame at first, so retain that observation.
struct WindowReadiness {
    private var recording = false
    private var frame = false
    private(set) var announced = false

    mutating func observe(started: Bool = false, image: Bool = false) -> Bool {
        recording = recording || started
        frame = frame || image
        guard !announced && recording && frame else { return false }
        announced = true
        return true
    }
}

@available(macOS 15.0, *)
private final class Monitor: NSObject, SCRecordingOutputDelegate, SCStreamDelegate, SCStreamOutput {
    private let lock = NSLock()
    private var readiness = WindowReadiness()
    private var unavailable = false
    var streamUnavailable: Bool { lock.withLock { unavailable } }
    var isReady: Bool { lock.withLock { readiness.announced } }
    private var finished = false
    private var failed = false
    var isFinished: Bool { lock.withLock { finished } }
    var hasFailed: Bool { lock.withLock { failed } }

    private func observe(started: Bool = false, image: Bool = false) {
        let ready = lock.withLock {
            !finished && !failed && readiness.observe(started: started, image: image)
        }
        if ready { message("window-recording-ready") }
    }
    func recordingOutputDidStartRecording(_ output: SCRecordingOutput) {
        observe(started: true)
    }
    func stream(_ stream: SCStream, didOutputSampleBuffer buffer: CMSampleBuffer,
                of type: SCStreamOutputType) {
        // Do not retain, copy or alter any pixel data. A started recorder alone
        // does not establish that the selected window has produced an image.
        guard type == .screen, buffer.isValid,
              let info = CMSampleBufferGetSampleAttachmentsArray(buffer, createIfNecessary: false)
                  as? [[SCStreamFrameInfo: Any]],
              let raw = info.first?[.status] as? Int,
              let status = SCFrameStatus(rawValue: raw) else { return }
        if status == .blank || status == .suspended || status == .stopped {
            lock.withLock { unavailable = true }
            return
        }
        guard status == .complete || status == .started, CMSampleBufferDataIsReady(buffer),
              CMSampleBufferGetImageBuffer(buffer) != nil else { return }
        lock.withLock { unavailable = false }
        observe(image: true)
    }
    func recordingOutputDidFinishRecording(_ output: SCRecordingOutput) {
        lock.withLock { finished = true }
    }
    func recordingOutput(_ output: SCRecordingOutput, didFailWithError error: Error) {
        lock.withLock {
            failed = true
            finished = true
        }
        message("Window recording failed (\((error as NSError).code)).")
    }
    func stream(_ stream: SCStream, didStopWithError error: Error) {
        lock.withLock { failed = true }
        message("Window stream stopped (\((error as NSError).code)).")
    }
}

@main
struct WindowRecorder {
    @MainActor static func main() async {
        guard #available(macOS 15.0, *) else {
            message("Window capture requires macOS 15 or later.")
            exit(2)
        }
        _ = NSScreen.screens
        // Never present a permission dialog from the helper.
        guard CGPreflightScreenCaptureAccess() else {
            message("Screen Recording access is unavailable.")
            exit(2)
        }
        let args = CommandLine.arguments
        guard args.count == 3 || args.count == 6 else { exit(2) }
        let bundle = args[2]
        do {
            let content = try await SCShareableContent.excludingDesktopWindows(
                true, onScreenWindowsOnly: false)
            let windows = content.windows.filter {
                $0.owningApplication?.bundleIdentifier == bundle && $0.windowLayer == 0
            }
            if args.count == 3 && args[1] == "list" {
                let candidates = windows.compactMap { window -> Candidate? in
                    guard let owner = window.owningApplication else { return nil }
                    let title = window.title ?? ""
                    // A Stage Manager thumbnail can be much smaller than
                    // its actual capture surface. Do not filter it by size.
                    guard !title.isEmpty || window.isOnScreen else { return nil }
                    return Candidate(id: window.windowID, pid: owner.processID, title: title)
                }
                FileHandle.standardOutput.write(try JSONEncoder().encode(candidates))
                return
            }
            guard args.count == 6, args[1] == "record",
                  let id = UInt32(args[3]), let pid = Int32(args[4]),
                  !FileManager.default.fileExists(atPath: args[5]) else {
                message("Invalid window selection or destination already exists.")
                exit(2)
            }
            let original = windows.first {
                $0.windowID == id && (pid == 0 || $0.owningApplication?.processID == pid)
            }
            let owner = pid == 0 ? original?.owningApplication?.processID : pid
            let deadline = ProcessInfo.processInfo.systemUptime + 6
            var candidate = original
            // Allow the editor to return from the Stage Manager strip. Confirm
            // a usable window twice, avoiding a capture mid-transition.
            var wasUsable = false
            while let owner, ProcessInfo.processInfo.systemUptime < deadline {
                let usable = usableWindow(candidate)
                if usable && wasUsable { break }
                wasUsable = usable
                try await Task.sleep(for: .milliseconds(250))
                candidate = await selectedWindow(id, owner, bundle)
            }
            guard let owner, let window = candidate, wasUsable, usableWindow(window) else {
                message("window-target-unavailable")
                message("Bring the selected editor forward at normal size and retry.")
                exit(3)
            }
            let monitor = Monitor()
            var stop = false
            signal(SIGINT, SIG_IGN)
            let end = DispatchSource.makeSignalSource(signal: SIGINT, queue: .main)
            end.setEventHandler { stop = true }
            end.resume()
            let filter = SCContentFilter(desktopIndependentWindow: window)
            let config = SCStreamConfiguration()
            // Use one bounded canvas for every editor.
            config.width = 2880
            config.height = 1800
            config.scalesToFit = true
            config.preservesAspectRatio = true
            config.ignoreShadowsSingleWindow = true
            config.minimumFrameInterval = CMTime(value: 1, timescale: 30)
            config.capturesAudio = false
            config.captureMicrophone = false
            config.showsCursor = false
            config.queueDepth = 4
            let stream = SCStream(filter: filter, configuration: config, delegate: monitor)
            let settings = SCRecordingOutputConfiguration()
            settings.outputURL = URL(fileURLWithPath: args[5])
            settings.outputFileType = .mov
            settings.videoCodecType = .h264
            let movie = SCRecordingOutput(configuration: settings, delegate: monitor)
            try stream.addRecordingOutput(movie)
            try stream.addStreamOutput(monitor, type: .screen,
                sampleHandlerQueue: DispatchQueue(label: "benchmark.first-frame"))
            try await stream.startCapture()
            // Poll actual window bounds, not the fixed-size encoded canvas.
            // A separate task keeps window enumeration off the stop path.
            var targetLost = false
            var stopForLoss = false
            let frameDeadline = ProcessInfo.processInfo.systemUptime + 5
            let watchdog = Task { @MainActor in
                var availability = WindowAvailability()
                while !Task.isCancelled && !stop && !monitor.hasFailed && !monitor.isFinished {
                    let current = await selectedWindow(id, owner, bundle)
                    guard !Task.isCancelled && !stop else { return }
                    let usable = usableWindow(current) && !monitor.streamUnavailable
                    let now = ProcessInfo.processInfo.systemUptime
                    if availability.lost(usable: usable, now: now) || (!monitor.isReady && now >= frameDeadline) {
                        message(monitor.isReady ? "window-target-lost" : "window-target-unavailable")
                        message("Bring the editor forward and keep it open at normal size throughout the recording.")
                        targetLost = true
                        // Keep the rest of a returning window for diagnosis. Any gap
                        // still invalidates coverage and can never be ranked.
                        stopForLoss = !monitor.isReady || current == nil
                        return
                    }
                    try? await Task.sleep(for: .milliseconds(750))
                }
            }
            while !stop && !stopForLoss && !monitor.hasFailed && !monitor.isFinished {
                try await Task.sleep(for: .milliseconds(25))
            }
            watchdog.cancel()
            try await stream.stopCapture()
            for _ in 0..<160 where !monitor.isFinished {
                try await Task.sleep(for: .milliseconds(40))
            }
            end.cancel()
            if targetLost { exit(4) }
            if !stop || !monitor.isFinished || monitor.hasFailed { exit(2) }
        } catch {
            message("Window capture unavailable (\((error as NSError).code)).")
            exit(2)
        }
    }
}
