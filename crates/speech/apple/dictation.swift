// macOS's own dictation, for single words. Only Swift can call it. It works on this computer, needs no
// permission besides the one for the microphone, and comes with the system or is fetched by it.

import AVFoundation
import Foundation
import Speech

/// Waits for something asynchronous. Never call it on the main thread.
private func wait<T: Sendable>(_ work: @escaping @Sendable () async -> T) -> T {
    let done = DispatchSemaphore(value: 0)
    nonisolated(unsafe) var result: T?
    Task.detached(priority: .userInitiated) {
        result = await work()
        done.signal()
    }
    done.wait()
    return result!
}

@available(macOS 26.0, *)
private struct Dictation: Sendable {
    let locale: Locale
    let format: AVAudioFormat

    static func transcriber(_ locale: Locale) -> DictationTranscriber {
        DictationTranscriber(
            locale: locale, contentHints: [.shortForm], transcriptionOptions: [], reportingOptions: [], attributeOptions: [])
    }

    /// The language of the user, or else English. Fetches what is missing.
    static func prepare() async throws -> Dictation {
        var locale: Locale?
        for wanted in Locale.preferredLanguages.prefix(1).map(Locale.init(identifier:)) + [Locale(identifier: "en-US")] where locale == nil {
            locale = await DictationTranscriber.supportedLocale(equivalentTo: wanted)
        }
        guard let locale else { throw Problem.language }
        let module = transcriber(locale)
        if let missing = try await AssetInventory.assetInstallationRequest(supporting: [module]) {
            try await missing.downloadAndInstall()
        }
        guard let format = await SpeechAnalyzer.bestAvailableAudioFormat(compatibleWith: [module]) else { throw Problem.format }
        return Dictation(locale: locale, format: format)
    }

    func hear(_ samples: [Float]) async throws -> String {
        let module = Dictation.transcriber(locale)
        // Or it would load everything anew for each word.
        let analyzer = SpeechAnalyzer(modules: [module], options: .init(priority: .userInitiated, modelRetention: .processLifetime))
        guard let sound = buffer(samples) else { throw Problem.format }
        let text = Task {
            var text = ""
            for try await result in module.results { text += String(result.text.characters) }
            return text
        }
        let (sounds, feed) = AsyncStream<AnalyzerInput>.makeStream()
        feed.yield(AnalyzerInput(buffer: sound))
        feed.finish()
        do {
            if let end = try await analyzer.analyzeSequence(sounds) {
                try await analyzer.finalizeAndFinish(through: end)
            } else {
                await analyzer.cancelAndFinishNow()
            }
        } catch {
            text.cancel()
            await analyzer.cancelAndFinishNow()
            throw error
        }
        return try await text.value
    }

    /// Mono at 16 kHz, in the format that the system wants.
    private func buffer(_ samples: [Float]) -> AVAudioPCMBuffer? {
        let count = AVAudioFrameCount(samples.count)
        guard let plain = AVAudioFormat(commonFormat: .pcmFormatFloat32, sampleRate: 16_000, channels: 1, interleaved: false),
            let from = AVAudioPCMBuffer(pcmFormat: plain, frameCapacity: count), let channel = from.floatChannelData
        else { return nil }
        from.frameLength = count
        samples.withUnsafeBufferPointer { channel[0].update(from: $0.baseAddress!, count: $0.count) }
        if format == plain { return from }
        let room = AVAudioFrameCount((Double(count) * format.sampleRate / plain.sampleRate).rounded(.up)) + 64
        guard let converter = AVAudioConverter(from: plain, to: format),
            let to = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: room)
        else { return nil }
        nonisolated(unsafe) var given = false
        var error: NSError?
        converter.convert(to: to, error: &error) { _, status in
            status.pointee = given ? .endOfStream : .haveData
            defer { given = true }
            return given ? nil : from
        }
        return error == nil ? to : nil
    }

    enum Problem: LocalizedError {
        case language, format
        var errorDescription: String? {
            switch self {
            case .language: "macOS has no dictation for your language."
            case .format: "macOS does not take this sound."
            }
        }
    }
}

private nonisolated(unsafe) var ready: Any?

/// Whether this macOS has it.
@_cdecl("dictation_exists")
public func dictationExists() -> Bool {
    if #available(macOS 26.0, *) { true } else { false }
}

/// Call this first, on the thread that calls the other one. Gives null, or what went wrong.
@_cdecl("dictation_prepare")
public func dictationPrepare() -> UnsafeMutablePointer<CChar>? {
    guard #available(macOS 26.0, *) else { return strdup("This macOS is too old for it.") }
    switch wait({ () -> Result<Dictation, any Error> in
        do { return .success(try await Dictation.prepare()) } catch { return .failure(error) }
    }) {
    case .success(let dictation):
        ready = dictation
        return nil
    case .failure(let error):
        return strdup(error.localizedDescription)
    }
}

/// What is said in these samples, mono at 16 kHz; null if it failed. Free it with `dictation_free`.
@_cdecl("dictation_hear")
public func dictationHear(_ samples: UnsafePointer<Float>, _ count: Int) -> UnsafeMutablePointer<CChar>? {
    guard #available(macOS 26.0, *), let dictation = ready as? Dictation, count > 0 else { return nil }
    let samples = Array(UnsafeBufferPointer(start: samples, count: count))
    return wait { try? await dictation.hear(samples) }.flatMap { strdup($0) }
}

@_cdecl("dictation_free")
public func dictationFree(_ text: UnsafeMutablePointer<CChar>?) {
    free(text)
}
