# ローカル音声認識エンジンの調査（teravoice S0 前）

調査日: 2026-12-30。対象機: Apple M1・8 GB・macOS 27.2.1。
表記: 【未確認】= 確かめられていない、【推測】= 筆者の推測。出典は URL か、手元のパス（SDK は `/Library/Developer/CommandLineTools/SDKs/MacOSX.sdk`、略して `SDK`）。
speech.cpp は `https://github.com/nyosegawa/speech.cpp`（v0.20.3、MIT）、Parapper は `https://github.com/Parakeet-Inc/Parapper-ASR`（MIT）。リポジトリ内のパスは `speech.cpp:docs/...` のように書く。

> 追記（2026-12-30、指揮役の測り直し）: 起動の約 25 秒は毎回ではなく、Metal の初回の準備だけだった（CPU で動かしても初回は同じ）。2 回目以降は 1 秒前後で使える。このため「押下時の読み込みは不可」という前提は成り立たない。値と条件は [../measurements.md](../measurements.md)。

## 0. 結論（先に）

- **推奨は二本立て**。①日本語の主力は **Kanaria を speech.cpp の libspeech（動的リンク。起動時 dlopen も可）で動かし、途中結果は自前の LocalAgreement で作る**（案 a）。②比較・フォールバック用に、**macOS 標準の SpeechAnalyzer（SpeechTranscriber の volatile results）を小さな Swift ブリッジで包む**。S0 でこの2つを同じ音声で並べて計測してから 1 つに絞る。
- 理由: M1・8 GB で常駐させるには、Kanaria（Q8_0 で約 330 MB RSS、実測は指揮役）か、OS 側が持つ SpeechAnalyzer（モデルは OS が管理し、自プロセスの RSS をほぼ増やさない【推測】）が現実的。ort や sherpa-onnx は動くが ONNX Runtime の同梱（数十 MB 級）と Kanaria の INT8/FP32 エンコーダ（264 MB / 1.03 GB）を CPU で回すことになり、Metal 利用の speech.cpp より利点が薄い。
- **前処理（前後 320 ms の無音＋先頭末尾 10 ms フェード）は libspeech が担う**ので、自前で書かなくてよい（案 a）。ort / sherpa-onnx では自前で書く必要がある。
- **LocalAgreement は libspeech に入っていない**（C API に無い）。speech.cpp の CLI・サーバーの共通コード（`speech.cpp:tools/common/transcript.cpp` の `agreed_beginning`）にあるので、そのロジックを Rust に移植する（数十行）。
- 「確定した文字を後から変えない（追記のみ）」は、Kanaria では**構造的には可能だが、確定が遅れる／誤字が固定される代償がある**（§4）。SpeechAnalyzer は volatile が書き換わる前提なので、追記のみにするなら finalized だけを入力する設計になり、遅延が大きい（§1.4）。

## 1. macOS の Speech framework

### 1.1 SFSpeechRecognizer（Objective-C。旧 API）

| 項目 | 内容 | 出典 |
|---|---|---|
| 言語 | Objective-C。ヘッダーあり（`SFSpeechRecognizer.h` ほか 10 個） | `SDK/System/Library/Frameworks/Speech.framework/Headers/` |
| Rust から | `objc2-speech` 0.3.2（2025-10-04、Zlib/Apache-2.0/MIT、DL 約 40 万）。ヘッダーから自動生成された objc2 バインディング。マクロ・ブロック（結果ハンドラ）は `block2` で渡す | https://crates.io/crates/objc2-speech 【crate 内の API 網羅度は未確認】 |
| オンデバイス | `SFSpeechRecognitionRequest.requiresOnDeviceRecognition`。ただし `SFSpeechRecognizer.supportsOnDeviceRecognition` が真のときだけ有効（ヘッダー 63 行付近の注記） | 同ヘッダー |
| 途中結果 | `shouldReportPartialResults`（既定 true）。部分結果は文全体が書き換わり得る（追記のみではない）【推測：Apple 資料は書き換えの有無を明記せず】 | `SFSpeechRecognitionRequest.h` |
| 句読点 | `addsPunctuation`（macOS 13+） | 同 |
| 時間制限 | ヘッダーに「1 分を超える認識タスクは停止する」とある（`SFSpeechRecognizer.h` 72 行付近）。サーバー認識前提の記述で、オンデバイスにも同じ上限が掛かるか【未確認】 | 同 |
| 許可 | 音声認識（`NSSpeechRecognitionUsageDescription`）とマイク（`NSMicrophoneUsageDescription`）の 2 つ | https://developer.apple.com/documentation/speech/asking-permission-to-use-speech-recognition |
| この Mac | ja の SFSpeechRecognizer 対応: true、オンデバイス対応: true（実測。小さな Swift で `supportedLocales` 等を問い合わせただけで、認識は実行していない） | 手元で確認 |

→ 1 分制限が残る点と、新 API の方が精度・機能が上であることから、SFSpeechRecognizer は**予備**。ただし Swift 不要（Rust だけで書ける）という利点がある。

### 1.2 SpeechAnalyzer / SpeechTranscriber / DictationTranscriber（macOS 26+）

- **Swift 専用**。`public actor SpeechAnalyzer`、`final class SpeechTranscriber`、`DictationTranscriber`、`AssetInventory` は Swift の `async`/`AsyncSequence` API で、`@objc` ではない。`Speech.framework/Headers` に対応するヘッダーは無い。
  出典: `SDK/System/Library/Frameworks/Speech.framework/Versions/A/Modules/Speech.swiftmodule/arm64e-apple-macos.swiftinterface`（742 行、Swift 6.4.2、`-target arm64e-apple-macos27.2`。以降「interface」と略す）。
  → objc2-speech からは呼べない。Swift の層が必須。
- 公式: https://developer.apple.com/documentation/Speech/SpeechAnalyzer ・ WWDC25 セッション 277 https://developer.apple.com/videos/play/wwdc2025/277
- 構成: `SpeechAnalyzer(modules:[transcriber])` に `AnalyzerInput(buffer: AVAudioPCMBuffer)` の `AsyncSequence` を流し、`transcriber.results` を `for try await` で読む。終了は `finalizeAndFinishThroughEndOfInput()` / `cancelAndFinishNow()`（interface）。
- **SpeechTranscriber と DictationTranscriber の違い**（interface と Apple 資料から）
  - `SpeechTranscriber`: 新しいモデル。プリセット `progressiveTranscription` など。`ReportingOption`: `volatileResults` / `alternativeTranscriptions` / `fastResults`。句読点の指定は無い（常に付く挙動か【未確認】）。
  - `DictationTranscriber`: 従来のキーボード音声入力相当。`punctuation`・`emoji`・`etiquetteReplacements`、`ContentHint`（`shortForm`, `farField`, `atypicalSpeech`, `customizedLanguage`）、プリセット `progressiveShortDictation` 等。カスタム言語モデルを使える。
- **日本語 ja-JP**: この Mac で `SpeechTranscriber.supportedLocales` と `DictationTranscriber.supportedLocales` の両方に `ja_JP` があり、`installedLocales` にも `ja_JP`（インストール済み）。`SpeechTranscriber.isAvailable` = true。`AssetInventory.maximumReservedLocales` = 5。（実測。モデルは未実行）
- **volatile / finalized**: `SpeechModuleResult.isFinal`（interface 333 行）。volatile は即時の暫定結果で後から書き換わり、finalized は確定で、その範囲の結果はもう来ない（WWDC25-277）。volatile を受けるには `reportingOptions` に `.volatileResults` が必要。`result.range`（`CMTimeRange`）と `SpeechAnalyzer.volatileRange` / `setVolatileRangeChangedHandler` で、まだ書き換わり得る範囲を知れる。
- **モデル資産**: `AssetInventory.status(forModules:)`（unsupported / downloading / supported / installed）→ `assetInstallationRequest(supporting:)` → `downloadAndInstall()`（`Progress` あり）。初回は OS が配信するため、ダウンロードの進捗表示が要る。`AssetInventory.reserve(locale:)` で最大 5 ロケールまで確保。
- **常駐とメモリ**: `SpeechAnalyzer.Options.modelRetention`: `whileInUse` / `lingering` / `processLifetime`（interface）。`SpeechModels.endRetention()` で保持を解く。ホットキーを押している間だけ使うなら `whileInUse`（または `lingering`）で、起動直後の遅延と常駐 RSS のトレードオフを S0 で計測する。
- **許可**: Apple 資料に「SFSpeechRecognizer だけが音声認識の許可手順の対象。SpeechAnalyzer の transcriber は音声を Apple のサーバーへ送らない」とある（https://developer.apple.com/documentation/speech/asking-permission-to-use-speech-recognition）。**音声認識の許可ダイアログが SpeechAnalyzer で出るかは【未確認】**（マイクの許可は確実に必要）。Rust 製の常駐アプリは Info.plist を持つ `.app` バンドルにしないと TCC（透明性・同意・制御）の許可が取れない【推測。S0 で確認】。
- **時間制限**: SpeechAnalyzer に SFSpeechRecognizer のような 1 分上限があるかは資料で見つからず【未確認】。長時間入力は WWDC25-277 が想定している用途。

### 1.3 macOS 27 での変更（interface の `@available(anyAppleOS 27, *)` から）

- `AnalyzerInput` に `init(buffer: CMReadySampleBuffer<…>)`、`bufferDuration`、`bufferFormat` を追加し、`buffer` プロパティは 27 で非推奨。
- `SpeechAnalyzer.Options.ignoresResourceLimits`（新）。8 GB の機種では、リソース制限が掛かって失敗する場合の回避に使える可能性【推測。意味は Apple の文書未確認】。
- 新型: `AnalyzerInputConverter`（`AVAudioBuffer` をアナライザーの形式へ変換し `[AnalyzerInput]` を返す）、`CaptureInputSequenceProvider`（`AVCaptureDevice` から直接入力列を作る）、`AssetInputSequenceProvider`（ファイル用）。
- `SFSpeechError.Code.cannotConfigureAudioSystem`（27）。
- 27 で `SpeechTranscriber` の `Result` に追加された型は無い（`text`・`alternatives`・`range`・`resultsFinalizationTime` のまま）。

### 1.4 Rust からの呼び方（Swift 専用 API）

| 方式 | 内容 | 長短 |
|---|---|---|
| A. 小さな Swift 静的ライブラリ＋C ABI | Swift 側で `@_cdecl("tv_stt_start")` 等を公開し、コールバック（C 関数ポインタ＋`void* user`）で結果を渡す。Rust は `extern "C"` で呼ぶ | 依存が最小。`swiftc` か SwiftPM が要る。Swift 標準ライブラリは macOS 12+ の OS 同梱で、アプリに同梱しなくてよい【推測：Swift 5.5+ の ABI 安定性に基づく】 |
| B. `swift-rs` クレート | `build.rs` から SwiftPM を呼んでリンクを自動化。1.0.9（2026-10-10） https://crates.io/crates/swift-rs | A を楽にするが依存が増える。オーバーヘッドは小さい |
| C. 子プロセス（Swift 製ヘルパー） | stdin/stdout で PCM と結果をやり取り | 常駐メモリの解放が確実（プロセスを終わらせる）。起動のたびに遅い |

- 推奨は A または B。音声取得を Swift 側（AVAudioEngine）に任せるか、Rust 側（cpal 等）で取って PCM だけ渡すかは S0 で決める。後者の方が Kanaria との共通化がしやすい。
- ビルドはこの Mac で重く走らせず、GitHub Actions で行う（共通規約）。今回は小さな Swift の問い合わせスクリプトのみを手元でコンパイルした。

## 2. Kanaria v1.0 を Rust に組み込む案

### 2.1 モデルの事実

- https://huggingface.co/Parakeet-Inc/kanaria（最終更新 2026-12-16）。Apache-2.0（重みと ONNX）。ReazonSpeech k2 v2（Apache-2.0）と ModernBERT-Ja-70M（MIT）由来。約 262 M パラメータの RNN-T（Zipformer 系エンコーダ）。
- ファイル（HF API で確認したサイズ）: `encoder.onnx` 1,031,438,346 B（FP32）、`encoder.q8.onnx` 264,416,316 B（動的 INT8）、`decoder.onnx` 11,796,276 B、`joiner.onnx` 10,748,942 B、`tokens.txt`、`model.json`。
- 入力: 16 kHz モノ、Kaldi fbank 80 次元（フレーム 25 ms・シフト 10 ms・povey 窓・プリエンファシス 0.97・20〜7600 Hz・dither 0・snip_edges false）。語彙 5,238、blank=0、predictor の初期文脈 (-1, 0)、出力フレーム 40 ms、**1 フレーム最大 1 トークン**（`model.json`）。
- 発話の長さ: 約 0.09〜60 秒（Python 例。`kanaria.py` の検査）。speech.cpp は 30 秒まで一括、超えたら静かな所で分割。
- **前処理（Parapper と同じ）**: 前後に **5120 サンプル（320 ms）の無音**を足し、元信号の先頭・末尾 **160 サンプル（10 ms）をフェード**（`kanaria.py` の `PAD`/`FADE`。HF の `examples/v1_0/python/kanaria.py`）。モデルカードの Python 例の旧版は無音を入れていない（speech.cpp の注記: `speech.cpp:docs/models/kanaria.md`）。精度への影響は CER 6.37%→6.19%（FP32）とわずか（同 doc）。
- 精度（asr-ja-bench 5 セット重み平均 CER、strict/flex）: 貪欲 6.19/3.89、beam 幅 4 で 6.14/3.85（HF README）。

### 2.2 比較表

| 観点 | (a) libspeech（speech.cpp） | (b) `ort` 直接 | (c) sherpa-onnx の Rust | (d) speech worker（子プロセス） |
|---|---|---|---|---|
| 実体 | ggml（Metal）＋GGUF（`Kanaria-262M-v1.0-Q8_0.gguf` 0.28 GB） | ONNX Runtime＋ONNX 4 ファイル | ONNX Runtime＋sherpa-onnx C++ | (a) を `speech worker kanaria-v1.0` で起動、JSON Lines で通信 |
| 依存・サイズ | リリース zip（macos-arm64-metal）7.3 MB（CLI＋`libspeech.4.dylib`。内訳は【未確認】）。ビルドは CMake。静的版 `speech-static` も CMake にある（`speech.cpp:CMakeLists.txt` 405 行） | `ort` 2.0.0-rc.15（2026-10-19、**まだ rc**）。`load-dynamic` なら `libonnxruntime.dylib` を別途用意（数十 MB 級【推測】）、`download-binaries` なら静的寄り【要確認】 | `sherpa-onnx` 2.0.4（2026-12-09、Apache-2.0）。既定は静的リンクで、`build.rs` が事前ビルド済みネイティブ lib を GitHub から取得 https://k2-fsa.github.io/sherpa/onnx/rust-api/install.html | (a) と同じ ＋ 子プロセス |
| 静的リンク | 可（`speech-static`）。ただし Metal・ggml 一式を含むため自前ビルド要（Actions）。公式リリースは動的 | `ort` の機能次第 | 既定が静的 | 不要 |
| メモリ解放 | `speech_model_free()` で解放（`speech.cpp:docs/c-api.md` 41 行）。動的ロードなら `dlclose` も可。Metal バッファが OS に即返るか【未確認】 | `Session` を drop。ORT のアリーナが OS に返らない可能性【推測】 | recognizer を drop。同上【推測】 | **プロセス終了で確実に全解放** |
| 前処理 | **ライブラリ内**（320 ms 無音・フェード・fbank・リサンプル。`speech.cpp:docs/models/kanaria.md`） | **自前**（Kaldi fbank・無音・フェードを Rust で。Parapper の `kaldi.rs` が参考実装: `Parapper-ASR:crates/parapper-models/src/asr/frontend/kaldi.rs`、MIT） | **一部自前**。fbank は sherpa 内蔵。無音・フェードは呼び出し側で足す【Kanaria 向けの設定可否は未確認】 | ライブラリ内（worker が受ける PCM は任意レート。`worker.md`「sample_rate は任意」） |
| デコード | 貪欲／beam 幅 4（`decoding` オプション） | 自前（Parapper に Rust 実装あり: `…/asr/decoder/`） | 貪欲、modified beam search | (a) と同じ |
| 速度 | 実測: 短文 約 0.25〜0.27 秒、起動〜使用可は Metal の初回 約 10〜32 秒・2 回目以降 0.74 秒、RSS 約 330 MB（指揮役の実測）。M5 の公称は p50 0.058 秒（Q8_0 貪欲） | CPU。M5 で FP32 p50 0.174 秒・INT8 0.152 秒（`speech.cpp:docs/models/kanaria.md`）。M1 は更に遅い【推測】 | CPU。公称 RTF 0.016（i9-12900K）。M1 は未計測【未確認】 | (a) ＋ IPC |
| 保守・成熟度 | 2026-12-27 に v0.20.3。★937。MIT。単独開発者【推測】。API は C ABI で安定版数あり（`SPEECH_API_VERSION` 4.9） | ort は大人気（DL 3,400 万）だが 2.0 が長期 rc | k2-fsa 公式で活発（v2.0.4、2026-12-09） | worker のプロトコル版 4。版が上がると呼び出し側の修正が要る（`worker.md`） |
| ライセンス | MIT（＋ggml MIT） | MIT/Apache-2.0（ort）＋ONNX Runtime MIT | Apache-2.0 | MIT |
| Rust 側の手間 | `bindgen` か手書き FFI（`speech.h` 1,763 行）。C 関数のみ | 大（前処理とデコードを自作） | 中（Kanaria の動作確認が要る） | 小（JSON Lines のみ） |
| 途中結果 | 自前 LocalAgreement（§3） | 自前 | 自前 | worker は Kanaria を**一括認識**するだけ。繰り返し認識は呼び出し側 |

補足:
- sherpa-onnx が Kanaria を読めることは、HF README の「sherpa-onnx 2.0.3 の Python API で測定」から分かる（https://huggingface.co/Parakeet-Inc/kanaria）。Rust 経由でそのまま動くか、トークン設定（context_size=2）の自動検出ができるかは【未確認】。
- `objc2`・`block2` は不要。libspeech は純 C ABI。
- `speech.cpp` の worker 文書は「ReazonSpeech・Parakeet・Haas は複数文を含む区間で文を落とす。1 発話ずつ送れ」と注意する（`speech.cpp:docs/worker.md`）。Kanaria についての記載は無く、同じ性質かは【未確認】。ホットキー区間は短い想定なので影響は小さい【推測】。

### 2.3 libspeech の使い方の要点（C API）

- 流れ: `speech_model_load(path, NULL, &model)` → `speech_request_new` → `speech_request_set_audio(samples, n, rate)`（任意レート、ライブラリが 16 kHz へ変換）→ `speech_transcribe(request)` → `speech_request_result` → `speech_result_text`。後始末は `speech_request_free` / `speech_model_free`。（`speech.cpp:docs/c-api.md` 冒頭の例）
- `speech_transcription_start/push/end`（逐次入力）は**ストリーミングモデル専用**（`chunk_size_ms` を持つ Nemotron 3.5 ASR Streaming と Haas-ja-v1.5 のみ）。Kanaria は `unsupported`（`speech.cpp:include/speech.h` 1300〜1330 行、`docs/c-api.md` 255 行付近）。
- オプション `decoding`（greedy/beam）、`decode_on_cpu`（Q8_0 は既定 true）、`threads`。`draft` オプションは Qwen3-ASR のみ対応と読める（`include/speech.h` 405 行付近、`src/families/qwen3-asr`）ので Kanaria では使えない【推測】。
- 動的ロード向け: `speech_api_version_major()` / `_minor()` がある（`speech.h` 68〜71 行）。dlopen して版を確認できる。
- サーバー（`speech serve`）の Realtime（`/v1/realtime`）にも途中結果はあるが、WebSocket と HTTP の常駐プロセスになり、常駐用途では (d) より重い。

## 3. 非ストリーミングで途中結果を出す方法

### 3.1 LocalAgreement 方式

1. 録音バッファ（先頭から現在まで）を一定間隔で丸ごと再認識する。
2. 直前の認識結果と今回の結果の**先頭の一致部分**だけを「確定」として出し、一致しない後ろは「暫定」（グレー表示等）。
3. 暫定は毎回書き換えてよい。確定は伸びる一方（追記のみ）。

### 3.2 speech.cpp の実装（確認済み）

- 仕様: 「ストリーミングでないモデルは、音声が届くたびに発話を再認識する（モデルが追いつく頻度で）。デルタは **2 回続けた認識が一致した先頭部分**。テキスト全体より短いこともあり、後の認識が変わった所と食い違うこともある」。最終結果（`completed` の `transcript`）はデルタを置き換える。（`speech.cpp:docs/server.md` 329〜336 行付近「Realtime transcription」）
- 実装: `speech.cpp:tools/common/transcript.{h,cpp}` の `agreed_beginning(earlier, later)`。**コードポイント単位の共通接頭辞**を取り、**単語境界（空白区切りの言語）まで戻して**、音声の切れ目で欠けた語を確定しない。後ろが丸ごと一致なら「最後の記号／空白まで」に限る（末尾は録音の切れ目が閉じてしまうため）。
- 配置: ライブラリ（`speech.h`）には**無い**（`grep agreed include/speech.h` は 0 件）。CLI・サーバーの共通部にある。→ Rust に移植が必要。
- 注意: 日本語は空白で区切らないため、語境界へ戻る処理が効かない。「最後の記号まで」に頼るか、移植時に日本語向けの安全幅（例: 末尾 N 文字を確定しない）を足す必要がある【推測】。
- Qwen3-ASR だけは前回の結果を `draft` として次の認識に渡して速くできる（同 doc）。Kanaria は対象外【推測】。

### 3.3 Parapper の実装（確認した範囲）

- Parapper は **Kanaria では途中結果を出していない**。途中字幕は**別のストリーミングモデル**（日本語チューニング版 Nemotron、320 ms）が出し、Kanaria は発話の区切りでの確定に使う（`Parapper-ASR:documents/how-to-use.md` のプリセット表：「日本語 ストリーミング字幕」＝ Nemotron で途中、Kanaria で確定）。
- 「日本語 軽量」プリセットは、Kanaria で発話の区切りごとに字幕を出し、途中表示は無し。
- VAD の発話区切りで 80 ms ごと（1280 サンプル）に PCM を積み、区切りまでの音声を認識要求に出す仕組みがある（`Parapper-ASR:crates/parapper-stt-engine/src/runtime.rs` の `take_pending_streaming_delta`）。これは**ストリーミングモデル向けの増分入力**で、Kanaria の LocalAgreement ではない。
- つまり LocalAgreement を Kanaria に使う実装例は speech.cpp のみ（確認した範囲）。

### 3.4 teravoice での設計案

- 押下中の音声を 16 kHz で蓄積。**0.5〜1.0 秒ごと**に先頭から再認識（短い発話なら 1 回 0.1〜0.3 秒、実測 0.25 秒前後なので間に合う）。
- コストは音声長に比例して増える（再認識は先頭から）。30 秒を超えたら、確定済みの先頭部分を切り捨てて、その後ろだけを再認識する窓方式にする（切り方の精度は S0 で確認）。
- カーソルへの出力は 2 層: **確定文字は追記のみ**（`CGEvent` で入力）、暫定部分は「入れて、次の暫定で消して入れ直す」か、最初は**暫定を入れず確定のみ**を入れる。後者なら追記のみで済む。前者は Backspace が前提で、アプリによって壊れる（IME・Undo 履歴）ので、暫定は S0 では見送る選択もある【推測】。
- 離したとき（ホットキー解放）に最終認識を 1 回行い、確定済み部分以降を追記して終える。最終結果が確定済みと食い違えば、**確定済みを優先（修正しない）**か、全置換するかの方針を決める（食い違いは「確定した文字を後から変えない」要件と衝突する）。

## 4. 「追記のみ」にできるか

| エンジン | 追記のみにできるか | 代償 |
|---|---|---|
| Kanaria＋LocalAgreement | できる（確定は一致した先頭だけ）。ただし確定が 1〜2 回分（0.5〜2 秒）遅れる。日本語は語境界がなく、一致が途切れやすい。2 回続けて同じ誤認識なら誤字も固定される | 離した時の最終認識との食い違い処理が必要 |
| SpeechAnalyzer（volatile） | volatile は書き換わる前提。追記のみなら finalized だけを使う。finalized のタイミングは Apple 側次第で、遅れる【推測。S0 で計測】 | 遅延。書き換えを使うなら Backspace 方式 |
| SFSpeechRecognizer | 部分結果が文全体を書き換え得る。追記のみは困難 | 1 分制限も残る |

## 5. S0（最初の計測ステップ）で確かめる項目

重いビルドは Actions で行い、手元は軽い確認に留める。

**A. Kanaria＋libspeech**
1. 公式リリース zip（`speech-0.20.3-macos-arm64-metal.zip`、7.3 MB）の内容と `libspeech.4.dylib` の大きさ。Rust から `dlopen` して `speech_api_version_*` が引けること。
2. Metal の初回の起動（10〜32 秒）の内訳と、再び遅くなる条件（GGUF の読み込み／Metal のシェーダコンパイル／ウォームアップ）。キャッシュ（Metal のパイプライン）で短縮できるか。`--no-warmup` 相当を C API で指定できるか。
3. `speech_model_free()` 後の RSS の戻り。Metal のバッファが解放されるか。常駐時はモデルを載せたままにするか、押下時にロードするか（2 回目以降は 0.74 秒なので後者も可能）。**アイドル時の RSS と、アンロード後の RSS**。
4. Q8_0 以外（Q5_K・Q4_K）の速度・RSS・CER 差。M1 での 2〜10 秒の発話の所要時間（実測は短文のみ）。
5. LocalAgreement の移植版で、日本語の確定遅延・誤確定の頻度（自分の声で 20 発話程度）。間隔 0.5 秒と 1.0 秒、貪欲と beam の比較。
6. `speech_request_set_audio` の最小長・最大長（30 秒）と、30 秒超で窓を切る方式の動作。無音のみの音声で幻覚トークンが出ないか（`kanaria.py` は全無音を除外している）。
7. スレッド数（`--threads`）と、押下中に他のアプリへ与える負荷（CPU 使用率）。

**B. SpeechAnalyzer（macOS 27）**
8. `SpeechTranscriber`（ja_JP、`volatileResults`＋`audioTimeRange`）の volatile の遅延と finalized の遅延（マイク入力、同じ発話を Kanaria と比較）。
9. `DictationTranscriber`（`progressiveShortDictation`）との精度・遅延の差、句読点の有無。
10. 許可: 音声認識の許可ダイアログが出るか、マイクのみか。`.app` バンドル・署名なしで TCC の許可が取れるか（Rust 単体バイナリだと取れるか）。
11. `modelRetention`（`whileInUse` / `lingering` / `processLifetime`）ごとの自プロセス RSS と、`com.apple.*` のシステムプロセス側の RSS（`speechrecognition` 系デーモンの常駐を含む。Activity Monitor で確認）。8 GB 機での合計。
12. 1 回の押下の最長時間（5 分・10 分で止まらないか）。`ignoresResourceLimits` の効果。
13. 初回の資産ダウンロード（未導入ロケール）の所要時間とサイズ。ja_JP はこの Mac で導入済み。

**C. 共通**
14. 精度の比較セット: 日本語の短文・長文・数字・固有名詞・英単語混じり・小声。同じ WAV を A と B に流し、CER を `jacer`（https://github.com/third-intelligence/jacer）で算出。
15. ホットキー押下から最初の暫定文字が出るまでの時間（体感の目標値は 0.5 秒以内【推測】）。
16. 入力: カーソル位置への挿入方式（`CGEvent` のキー送出／ペースト／Accessibility API）の遅延と互換性。追記のみ方式で崩れるアプリの一覧。
17. 常駐プロセスの idle CPU（0% 近く）、wake up 回数、電力。
18. Swift ブリッジ（案 A）の最小プロトタイプのビルド時間と成果物の大きさ（Actions）。

## 6. 参考にしたもの（出典一覧）

- Kanaria v1.0: https://huggingface.co/Parakeet-Inc/kanaria （README・`onnx/v1_0/model.json`・`examples/v1_0/python/kanaria.py`）
- speech.cpp: https://github.com/nyosegawa/speech.cpp （v0.20.3、`docs/c-api.md`・`docs/worker.md`・`docs/server.md`・`docs/models/kanaria.md`・`docs/install.md`・`include/speech.h`・`CMakeLists.txt`・`tools/common/transcript.{h,cpp}`）。リリース: https://github.com/nyosegawa/speech.cpp/releases/tag/v0.20.3
- Parapper: https://github.com/Parakeet-Inc/Parapper-ASR （`documents/how-to-use.md`・`documents/developer/kanaria-artifacts.md`・`crates/parapper-models/Cargo.toml`（`ort = =2.0.0-rc.12`、`load-dynamic`）・`crates/parapper-stt-engine/src/runtime.rs`）
- Apple: https://developer.apple.com/documentation/Speech/SpeechAnalyzer 、https://developer.apple.com/videos/play/wwdc2025/277 、https://developer.apple.com/documentation/speech/asking-permission-to-use-speech-recognition
- 手元の SDK: `/Library/Developer/CommandLineTools/SDKs/MacOSX.sdk/System/Library/Frameworks/Speech.framework/`（`Headers/`、`Versions/A/Modules/Speech.swiftmodule/arm64e-apple-macos.swiftinterface`）
- crates: https://crates.io/crates/objc2-speech 、https://crates.io/crates/ort 、https://crates.io/crates/sherpa-onnx 、https://crates.io/crates/swift-rs
- sherpa-onnx Rust: https://k2-fsa.github.io/sherpa/onnx/rust-api/install.html
- 調査用に取得したソース: `$TMPDIR/research1/`（speech.cpp・Parapper-ASR の浅い clone）、`$TMPDIR/sw/`（ロケール問い合わせ用の Swift 数行）。teravoice の他のファイルは変更していない。
