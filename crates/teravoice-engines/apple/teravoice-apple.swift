// macOS 標準の音声認識（SpeechAnalyzer）を動かす補助プロセス。1 回の録音ごとに起動し、終わったら終了する。
// SpeechAnalyzer は Swift からしか呼べないので、この部分だけ Swift で書く。
//
//   teravoice-apple <言語（例: ja-JP）>   標準入力の音声を認識する
//   teravoice-apple --status <言語>       モデルの状態を 1 行で出す（installed / supported / unsupported / downloading）
//   teravoice-apple --install <言語>      モデルを取得する
//
// 標準入力: [長さ（バイト、UInt32 LE）][16 kHz モノラル 16 ビット PCM] の繰り返し。長さ 0 で話し終わり。
// 標準出力: 1 行 1 個の JSON。type は installing / ready / partial / final / end / error。
// partial は、直前の final より後ろの、まだ変わりうる文字の全体。
import AVFoundation
import Speech

func send(_ type: String, _ text: String? = nil) {
    var message = ["type": type]
    message["text"] = text
    guard var line = try? JSONSerialization.data(withJSONObject: message) else { return }
    line.append(0x0A)
    try? FileHandle.standardOutput.write(contentsOf: line)
}

struct Failure: LocalizedError {
    let errorDescription: String?
    init(_ text: String) { errorDescription = text }
}

func transcriber(_ language: String) async throws -> SpeechTranscriber {
    guard SpeechTranscriber.isAvailable,
        let locale = await SpeechTranscriber.supportedLocale(equivalentTo: Locale(identifier: language))
    else { throw Failure("macOS speech recognition does not support \(language) on this Mac") }
    // fastResults が無いと、途中結果がほとんど出ず話し終わりにまとめて届く（実測）
    return SpeechTranscriber(
        locale: locale, transcriptionOptions: [], reportingOptions: [.volatileResults, .fastResults],
        attributeOptions: [])
}

func install(_ module: SpeechTranscriber) async throws {
    if await AssetInventory.status(forModules: [module]) == .installed { return }
    send("installing")
    try await AssetInventory.assetInstallationRequest(supporting: [module])?.downloadAndInstall()
}

/// 標準入力を最後まで読み続ける。準備ができる前の音声もためておく。
func readAudio(_ format: AVAudioFormat) -> AsyncStream<AVAudioPCMBuffer> {
    AsyncStream { audio in
        Thread.detachNewThread {
            let input = FileHandle.standardInput
            while true {
                guard let head = try? input.read(upToCount: 4), head.count == 4 else { exit(0) }  // 取り消し
                let length = head.withUnsafeBytes { Int(UInt32(littleEndian: $0.loadUnaligned(as: UInt32.self))) }
                if length == 0 { return audio.finish() }
                var bytes = Data()
                while bytes.count < length {
                    guard let more = try? input.read(upToCount: length - bytes.count), !more.isEmpty else { exit(0) }
                    bytes.append(more)
                }
                guard let buffer = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: AVAudioFrameCount(length / 2)),
                    let samples = buffer.int16ChannelData
                else { continue }
                buffer.frameLength = buffer.frameCapacity
                _ = bytes.copyBytes(to: UnsafeMutableRawBufferPointer(start: samples[0], count: length / 2 * 2))
                audio.yield(buffer)
            }
        }
    }
}

func recognize(_ language: String) async throws {
    guard let source = AVAudioFormat(commonFormat: .pcmFormatInt16, sampleRate: 16000, channels: 1, interleaved: true)
    else { throw Failure("the audio format is not available") }
    let audio = readAudio(source)
    let module = try await transcriber(language)
    try await install(module)
    guard let format = await SpeechAnalyzer.bestAvailableAudioFormat(compatibleWith: [module], considering: source)
    else { throw Failure("no audio format is available for \(language)") }
    let analyzer = SpeechAnalyzer(modules: [module], options: .init(priority: .userInitiated, modelRetention: .whileInUse))
    let (sequence, input) = AsyncStream<AnalyzerInput>.makeStream()
    try await analyzer.start(inputSequence: sequence)
    send("ready")
    let results = Task {
        for try await result in module.results {
            send(result.isFinal ? "final" : "partial", String(result.text.characters))
        }
    }
    let converter = format == source ? nil : AVAudioConverter(from: source, to: format)
    for await buffer in audio {
        guard let converter else {
            input.yield(AnalyzerInput(buffer: buffer))
            continue
        }
        let capacity = AVAudioFrameCount(Double(buffer.frameLength) * format.sampleRate / source.sampleRate) + 64
        guard let converted = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: capacity) else { continue }
        var given = false
        var problem: NSError?
        converter.convert(to: converted, error: &problem) { _, status in
            status.pointee = given ? .noDataNow : .haveData
            defer { given = true }
            return given ? nil : buffer
        }
        if converted.frameLength > 0 { input.yield(AnalyzerInput(buffer: converted)) }
    }
    input.finish()
    try await analyzer.finalizeAndFinishThroughEndOfInput()
    try await results.value
    send("end")
}

@main struct Main {
    static func main() async {
        signal(SIGPIPE, SIG_IGN)
        let arguments = CommandLine.arguments.dropFirst()
        let language = arguments.last ?? "ja-JP"
        do {
            switch arguments.first {
            case "--status":
                guard let module = try? await transcriber(language) else { return print("unsupported") }
                print(await AssetInventory.status(forModules: [module]))
            case "--install":
                try await install(try await transcriber(language))
                send("end")
            default:
                try await recognize(language)
            }
        } catch {
            send("error", error.localizedDescription)
            exit(1)
        }
    }
}
