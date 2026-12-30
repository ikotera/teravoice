# クラウド音声認識 API 調査（teravoice 用）

確認日: 2026-12-30（全項目。取得は公式ドキュメントの Markdown 版を curl で読んだ）。
凡例: 【未確認】= 公式資料で確かめられなかった点、【推測】= 筆者の推測。料金は USD、API 利用（従量課金）の標準価格。

## 1. 結論（先に）

- **Claude は音声入力・音声認識を受け付けない**（§4）。使うなら文字起こし後の整形（誤変換の修正・句読点・フィラー除去）だけ。低遅延の現行モデルは `claude-haiku-5-5`。
- **ストリーミング認識の第一候補: Gemini `gemini-transcribe-live-1`**。理由: 日本語（`ja-JP`）を公式に明記、押している間だけの手動区切り（Manual VAD）に対応、途中結果（interim）が専用フィールドで来る、料金が OpenAI の約 38%（約 $0.0064/分 vs $0.017/分）。制約は 1 セッション最大 10 分、Rust 公式 SDK なし。
- **第二候補: OpenAI `gpt-live-transcribe`**（Realtime の transcription セッション）。手動 commit 可・Bearer キーのみで簡単。日本語の明記は見つからず【未確認】。
- 一括認識: OpenAI `gpt-transcribe`（$0.0045/分）、Gemini `gemini-transcribe-1`（約 $0.0032/分）。
- 整形（任意）: `claude-haiku-5-5`（入力 $0.10 / 出力 $0.50 per 1M トークン）。Gemini の SMART モード（§3）で整形まで済むなら不要な可能性がある【推測】。
- 旧モデル（`whisper-1`・`gpt-4o-transcribe`・`gpt-4o-mini-transcribe`）は 2027-02-26 に停止予定。新規に採用しない。

## 2. 比較表

| 項目 | OpenAI | Gemini | Claude |
|---|---|---|---|
| ストリーミング認識 | 可（Realtime transcription、WebSocket） | 可（Live API、WebSocket） | **不可**（音声を受け付けない） |
| ストリーミング用モデル | `gpt-live-transcribe`（他に `gpt-realtime-whisper`、`gpt-transcribe` は commit 後のみ） | `gemini-transcribe-live-1` | なし |
| 一括認識モデル | `gpt-transcribe`（`/v1/audio/transcriptions`） | `gemini-transcribe-1`（Interactions API） | なし |
| 入力音声形式（ストリーム） | PCM16 モノラル 24 kHz（base64） | 生 PCM16 リトルエンディアン 16 kHz または 8 kHz（`audio/pcm;rate=16000`、100 ms 刻み推奨） | — |
| 入力音声形式（一括） | flac, mp3, mp4, mpeg, mpga, m4a, ogg, wav, webm。25 MB まで | WAV, MP3, AIFF, AAC, OGG, FLAC, M4A, Opus ほか。20 MB 超は Files API。最長 8 時間 | — |
| 部分結果 | `conversation.item.input_audio_transcription.delta`（差分テキスト） | `server_content.interim_input_transcription`（暫定）と `input_transcription`（確定） | — |
| 押している間だけ（手動区切り） | 可: `turn_detection: null` ＋ `input_audio_buffer.commit` | 可: `automatic_activity_detection.disabled=true` ＋ `activity_start`/`activity_end` | — |
| 料金（ストリーム） | $0.017/分 | 入力 $2.50/1M tok、出力 $15/1M tok。換算 約 $0.0064/分 | — |
| 料金（一括） | $0.0045/分 | 約 $0.0032/分 | — |
| 日本語 | 【未確認】（言語ヒントは ISO 639-1 コード可。日本語の明記・精度の記載なし） | 明記あり（`ja-JP`、88 言語、自動検出とコードスイッチ対応） | 文字起こし後の整形なら可（多言語対応） |
| セッション制限 | 【未確認】（連続時間の上限の記載を見つけられなかった） | 連続ストリーム最大 10 分 | — |
| 保持・学習（API） | 学習に使わない。Realtime は不正利用監視ログを最大 30 日保持。`/v1/audio/transcriptions` は保持なし | 有料枠は学習に使わない（ログは不正利用検知のため限定期間）。**無料枠は学習・人間のレビューに使う** | 学習に使わない。内容は既定で保持しない（Covered Models 除く） |
| 認証 | `Authorization: Bearer <APIキー>`、短命の client secret も可 | API キー（`?key=` または `x-goog-api-key`）、短命の ephemeral token も可 | `x-api-key` または `Authorization: Bearer` |
| Rust 公式 SDK | なし（コミュニティ製 async-openai。transcription セッション対応は【未確認】） | なし（公式は Python・JS・Go・Java・C#） | あり（`anthropic` クレート、ベータ） |

## 3. 提供者別の詳細

### 3.1 OpenAI
- 現行の推奨は **`gpt-live-transcribe`**（ストリーミング）と **`gpt-transcribe`**（一括）。
  - 「Start with `gpt-live-transcribe`」: https://developers.openai.com/api/docs/guides/realtime-transcription （確認 2026-12-30）
  - 「Start with `gpt-transcribe`. This is the recommended model for transcribing recorded speech」: https://developers.openai.com/api/docs/guides/speech-to-text （確認 2026-12-30）
- 接続: `wss://api.openai.com/v1/realtime?intent=transcription`（URL に `model` を付けない）。接続後に `session.update` を送る。
  ```json
  {"type":"session.update","session":{"type":"transcription","audio":{"input":{
    "format":{"type":"audio/pcm","rate":24000},
    "transcription":{"model":"gpt-live-transcribe"},"turn_detection":null}}}}
  ```
  出典: 上記 realtime-transcription ガイド。`gpt-live-transcribe` は `server_vad`・`semantic_vad` 非対応で、`turn_detection` は省略か `null`。
- 音声送信: `input_audio_buffer.append`（base64 の PCM16）。ホットキーを離したら `input_audio_buffer.commit` で最終結果が来る。部分結果は `…input_audio_transcription.delta`、確定は `…completed`（`item_id` で突き合わせ）。出典: 同ガイド。
- 遅延設定: `audio.input.transcription.delay` に `minimal`/`low`/`medium`/`high`/`xhigh`。ミリ秒は固定でなく実測が必要。出典: 同ガイド。
- ヒント: `prompt`、`keywords`、`languages`（単数の `language` は使えない）。`gpt-live-transcribe` は単語タイムスタンプ・話者ラベル・信頼度を返さない。出典: 同ガイド。
- `gpt-transcribe` を Realtime で使うと commit 後に delta が出る（途中結果は commit 後のみ）。ホットキー中のリアルタイム表示には `gpt-live-transcribe` を使う。出典: 同ガイド。
- 料金: `gpt-live-transcribe` $0.017/分、`gpt-realtime-whisper` $0.017/分、`gpt-transcribe` $0.0045/分、`gpt-4o-transcribe` $0.006/分、`gpt-4o-mini-transcribe` $0.003/分。出典: https://developers.openai.com/api/docs/pricing （確認 2026-12-30）。Free 枠は `gpt-live-transcribe` 非対応、Build 枠は 2,000 RPM。出典: https://developers.openai.com/api/docs/models/gpt-live-transcribe
- 廃止予定: `whisper-1`・`gpt-4o-transcribe`・`gpt-4o-mini-transcribe`・`gpt-4o-transcribe-diarize` は 2027-02-26 に停止、後継は `gpt-live-transcribe` または `gpt-transcribe`。出典: https://developers.openai.com/api/docs/deprecations
- 保持: 「data sent to the OpenAI API is not used to train or improve OpenAI models (unless you explicitly opt in)」。不正利用監視ログは既定で最大 30 日。表では `/v1/audio/transcriptions` は学習 No・監視ログ None、`/v1/realtime` は学習 No・監視ログ 30 日。出典: https://developers.openai.com/api/docs/guides/your-data （確認 2026-12-30）。`transcription_sessions` 経路の行は表に無く【未確認】（【推測】`/v1/realtime` と同じ扱い）。
- SDK: 公式は TypeScript・Python・C#・Go・Java・Ruby など。Rust は「コミュニティ」欄の async-openai のみ。出典: https://developers.openai.com/api/docs/libraries → Rust では tokio-tungstenite で WebSocket、reqwest で HTTP を直接叩くのが確実【推測】。

### 3.2 Google Gemini
- 専用 STT モデルがある。**`gemini-transcribe-live-1`**（ストリーミング）と **`gemini-transcribe-1`**（一括）。旧世代 `gemini-3.5-transcribe` は「Gemini Transcribe 1 / Live 1 への更新を推奨」。出典: https://ai.google.dev/gemini-api/docs/models （確認 2026-12-30）
- `gemini-transcribe-live-1`: 「interim and finalized transcripts across 88 languages」「raw 16-bit PCM, including 8 kHz and 16 kHz」「Up to 10 minutes per continuous streaming session」。ツール呼び出しや話者分離・単語タイムスタンプは非対応。出典: https://ai.google.dev/gemini-api/docs/models/gemini-transcribe-live-1
- 接続: `wss://generativelanguage.googleapis.com/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent?key=<APIキー>`。setup で `model: "models/gemini-transcribe-live-1"`、`generationConfig.responseModalities: ["TEXT"]`、`inputAudioTranscription: {languageCodes: []}`（空で自動検出、`["ja-JP"]` で指定も可）。音声は `realtimeInput.audio`（base64、`audio/pcm;rate=16000`）。出典: https://ai.google.dev/gemini-api/docs/live-api/live-transcribe （確認 2026-12-30）
- 部分結果: `interim_input_transcription`（暫定。UI の仮表示用）と `input_transcription`（話者が止まる・区切ったときの確定）。出典: 同ガイド。
- 押している間だけ: 自動 VAD を `disabled=true` にし、`activity_start`/`activity_end` を送る（ガイドの「Manual VAD (Push-to-Talk)」）。ストリーム終了は `audioStreamEnd`。出典: 同ガイド。
- 機能: `custom_vocabulary`（最大 1,000 語。英単語混じりの固有名詞に有効）。`mode="SMART"` はフィラー除去・整形を行い、`input_transcription.text` は**セッション累積全文**を返す（差分ではなく置換が必要）。既定の `VERBATIM` は逐語（フィラー・言い直しを保持）。SMART は音声による編集指示（voice editing）も有効になる。出典: 同ガイド。日本語での SMART の品質は【未確認】。
- 料金（有料枠）: `gemini-transcribe-live-1` は入力 音声 $2.50/1M tok・出力 テキスト $15/1M tok、換算 約 $0.0064/分（音声 25 tok/秒、出力 175 tok/分の前提）。`gemini-transcribe-1` は約 $0.0032/分。無料枠は無料だが「Used to improve our products: Yes」。出典: https://ai.google.dev/gemini-api/docs/pricing
- 一括認識:
  - 推奨: `gemini-transcribe-1` を Interactions API（`POST /v1beta/interactions`）で呼ぶ。最長 8 時間・93 言語・単語タイムスタンプ・話者分離・1,000 語の語彙。出典: https://ai.google.dev/gemini-api/docs/transcribe
  - 汎用: 音声を `generateContent` に渡す方法もある（インライン 20 MB まで、超えれば Files API。音声は 32 tok/秒）。形式は wav, mp3, aiff, aac, ogg, flac ほか。出典: https://ai.google.dev/gemini-api/docs/audio （`generateContent` で `gemini-transcribe-1` が使えるかは【未確認】）
- 保持・学習: 無料枠は入出力を製品改善に使い、人間のレビュアーが読むことがある。有料枠（課金設定済み Cloud プロジェクト）は「doesn't use your prompts … or responses to improve our products」、ログは不正利用検知のため「限定期間」保持（日数は文書内で見つからず【未確認】）。出典: https://ai.google.dev/gemini-api/terms （確認 2026-12-30）。→ teravoice で使うなら**有料枠必須**。
- 認証: API キー。クライアント直結用の ephemeral token（`/v1beta/auth_tokens`）もあるが、ページ冒頭の注記が対象とするモデルに `gemini-transcribe-live-1` が入るか【未確認】。出典: https://ai.google.dev/gemini-api/docs/ephemeral-tokens
- SDK: 公式 Google GenAI SDK は Python・JS/TS・Go・Java・C#。Rust なし。出典: https://ai.google.dev/gemini-api/docs/libraries → WebSocket/HTTP を直接叩く。

## 4. Anthropic Claude

### 4.1 音声対応の可否: 不可
- Haiku 5.5 の仕様表: 「Input → output | Text and images → text」。出典: https://platform.claude.com/docs/en/models/haiku-5-5/overview （確認 2026-12-30）
- Messages API の入力ブロック種別は text・image・document などで、**audio ブロックは無い**。出典: https://platform.claude.com/docs/en/api/messages （確認 2026-12-30。全文検索で audio ブロックの記述が無いことを確認）
- 公式 SDK リポジトリの要望「Audio input support in Messages API」は、2026-08-06 に担当者が「new API content type」であり SDK では対応できないとして Closed（not planned）にした。出典: https://github.com/anthropics/anthropic-sdk-python/issues/1198 （確認 2026-12-30）。→ 現時点の計画なしと解釈できるが、将来の追加は【未確認】。
- Claude のアプリや Claude Code の音声入力は別機能で、API キーでは使えず、API の音声認識として使えない（第三者の調査記事 https://metawhisp.com/blog/can-claude-transcribe-audio による。公式一次資料での確認は未実施で【未確認】）。

### 4.2 整形用途の推奨モデル
- **`claude-haiku-5-5`**: 比較的遅延が「Fastest」。入力 $0.10 / 出力 $0.50 per 1M tok（プロンプト 100,000 tok 以下。超えると $0.50 / $2.50）。コンテキスト 1M、最大出力 128K。「latency-sensitive tasks such as classification, extraction」向け。思考は adaptive（`effort` で調整可）。退役は 2027-10-07 より前にはならない。出典: https://platform.claude.com/docs/en/about-claude/models/overview 、https://platform.claude.com/docs/en/about-claude/pricing （確認 2026-12-30）
- 次点 `claude-sonnet-5-6`（Fast、$2 / $10）。整形だけなら過剰で【推測】。
- ストリーミング: Messages API の `stream: true`（SSE）で出力を逐次受け取れる。出典: https://platform.claude.com/docs/en/build-with-claude/streaming
- 目安: 1 回の整形が入力約 300 tok・出力約 300 tok なら約 $0.00018（約 0.03 円）【推測・計算値】。遅延の実測値は【未確認】（要ベンチマーク）。
- 保持: 「Retained data is never used for model training without your express permission」。会話内容は既定で保持しない。例外の Covered Models（Fable 5.x、Mythos 5.x、Opus 5.6）は 30 日保持で、Haiku 5.5 は一覧に無い。出典: https://platform.claude.com/docs/en/manage-claude/api-and-data-retention （確認 2026-12-30）。ただし商用規約の全体や不正利用検知での保持例外（「Retention regardless of arrangement」節）は未精査で【未確認】。
- 認証: `x-api-key`（旧）または `Authorization: Bearer <トークン／API キー>`。出典: https://platform.claude.com/docs/en/api/overview
- Rust: 公式 SDK `anthropic`（`cargo add anthropic`、**ベータ**。1.0 前は破壊的変更あり。非同期・ストリーミング補助あり）。出典: https://platform.claude.com/docs/en/cli-sdks-libraries/sdks/rust

## 5. teravoice への示唆
- 構成案【推測】: マイク（CPAL 等）→ 16 kHz PCM16 → Gemini Live（Manual VAD、ホットキーで `activity_start`/`activity_end`）→ interim をカーソル位置へ仮挿入 → 確定で置換。OpenAI は 24 kHz へのリサンプルが必要で、`commit` で区切る。
- 1 回の押下は 10 分以内で足りるが、セッションを使い回すと 10 分で切れる。押下ごとに接続するか、再接続を実装する必要がある【推測】。
- ユーザーデータの扱い: Gemini は有料枠、OpenAI は監視ログ 30 日、Claude は既定で保持なし。いずれも API 利用では学習に使わない（Gemini 無料枠を除く）。
- 未検証: 日本語＋英単語混じりの認識精度・遅延は 3 社とも実測が必要。最初に同じ録音で `gemini-transcribe-live-1` と `gpt-live-transcribe` を比較する（API 呼び出しは本調査では行っていない）。

## 6. 主な出典 URL（確認日はすべて 2026-12-30）
- OpenAI: https://developers.openai.com/api/docs/guides/realtime-transcription / …/guides/speech-to-text / …/pricing / …/deprecations / …/guides/your-data / …/libraries / …/models/gpt-live-transcribe / …/models/gpt-transcribe
- Gemini: https://ai.google.dev/gemini-api/docs/live-api/live-transcribe / …/models/gemini-transcribe-live-1 / …/transcribe / …/audio / …/pricing / …/terms / …/libraries
- Claude: https://platform.claude.com/docs/en/about-claude/models/overview / …/models/haiku-5-5/overview / …/about-claude/pricing / …/api/messages / …/manage-claude/api-and-data-retention / …/cli-sdks-libraries/sdks/rust
