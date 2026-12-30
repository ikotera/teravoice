# 調査: ホットキーと文字の挿入（teravoice）

- 作成: 2026-12-30。対象: macOS 27.2.1・Apple M1・日本語 IME 利用。teravoice の計画（S0 の前）のための調査で、実装はしていない。
- 凡例: 事実は出典（URL またはパス）つき。**【未確認】** は実機で見ていない／出典が1つしかない点、**【推測】** は筆者の推論。
- 調べ方の制約: 合成のキー・マウス入力の送信、イベントタップの作成、許可のダイアログ表示、ビルドはしていない。したがって「実機で動いた」という記述は本書に1つもない。
- 出典の略称: VI = VoiceInk（https://github.com/Beingpax/VoiceInk 、調査時点 04b5e38・2026-12-30）、Handy = https://github.com/cjpais/Handy （cbde284・2026-12-21）、terahid・mouse-dict-ocr = 自作（`~/Github/` 直下）。

## 0. 結論（要約）

1. **ホットキーは Carbon `RegisterEventHotKey` の押下（kind 5）と解放（kind 6）の両方を登録する**。許可は不要。cmd+delete の元の動作は全アプリで失われる（これは仕様として受け入れる）。「cmd を先に離した」場合の解放通知は **【未確認】** なので、記録中だけ短い周期でキーの押下状態を見る保険を置く（S0 で確認）。
2. **挿入は (a) CGEvent の Unicode 文字列（20 UTF-16 単位ごと、flags=0、private なイベントソース）を主**にし、**(b) クリップボード＋cmd+V を代替**にする。(c) AX は「補助（選択範囲・文脈の読み取り、対応アプリでの置換）」、(d) 入力メソッド（IMK）は採らない。
3. **押している間は「追記だけ」**（確定した分だけ入れる。未確定の末尾は別窓に出す）を既定にする。**cmd が物理的に押されている間に backspace を送らない**（cmd+delete＝行ごと削除になりうる。かつ自分のホットキーを再発火させうる）。途中結果の訂正は S0 で「安全に取り消せる」と実証できた場合だけ許す。
4. **設定画面は別プロセス**（同じ実行ファイルを `--settings` で起動し、閉じたら終了）を推奨。常駐側は NSStatusItem とメニューだけにする。
5. **マイクは cpal を第一候補**にして押した時に開く。開始の遅れは実機で測る（S0）。AVAudioEngine は第二候補、CoreAudio の AUHAL 直叩きは遅れが大きい場合の最終手段。

## 1. ホットキー

### 1.1 Carbon `RegisterEventHotKey`

| 項目 | 内容 | 出典・確度 |
|---|---|---|
| 押下・解放 | `kEventClassKeyboard` の `kEventHotKeyPressed`(5) と `kEventHotKeyReleased`(6) の両方が来る。両方を `InstallEventHandler` の種別リストに入れる | https://raw.githubusercontent.com/soffes/HotKey/main/Sources/HotKey/HotKeysController.swift 、https://raw.githubusercontent.com/sindresorhus/KeyboardShortcuts/main/Sources/KeyboardShortcuts/HotKey.swift （両方を購読）。値 6 は https://pkg.go.dev/github.com/tmc/apple/carbon |
| 許可 | 不要（入力監視もアクセシビリティも） | https://docs.rs/carbonhotkey/0.1.0/carbonhotkey 、`~/Github/terahid/docs/measurements.md` §2（cmd+space を許可なしで登録・解除できた実測） |
| 元の動作 | 登録した組み合わせはシステムが先に取り、前面のアプリには届かない（`noErr` を返して処理済みにする）。**cmd+delete を登録すると、テキスト欄の「行頭まで削除」、Finder の「ゴミ箱へ移動」が全アプリで効かなくなる** | 挙動の根拠は https://github.com/georgemandis/fulton/commit/9f7b415 （登録で「keystrokes を swallow」）。cmd+delete 固有の確認は **【未確認】**（S0） |
| 通知される場所 | イベントは `NSApplication.run` のループが配る。`CFRunLoopRun` だけでは届かない | fulton の上記 commit、`~/Github/terahid/crates/terahid-mac/src/hotkey.rs` 冒頭のコメント |
| 修飾キーだけ先に離す | cmd を先に離したときに解放通知が来るか／遅れるか／来ないか | **【未確認】**（Carbon の公式資料に記述なし）。【推測】キー本体が離れた時点が解放で、修飾キーの先離しでは来ないか遅れる可能性 |
| 自己再発火 | 自分が合成したイベントも同じ経路を通る。物理 cmd が押されたまま backspace を送ると cmd+delete と見なされ、自分のホットキーが再発火しうる | **【推測】**（S0 で確認。§2.3） |
| 自描画のアプリ | Zed のように前面のアプリが先にキーを消費すると Carbon が発火しない、という報告が1件 | https://dev.to/quicopy/the-macos-global-shortcut-that-wont-fire-in-zed-when-a-23-year-old-carbon-api-meets-a-self-drawn-24o9 （単一の記事。**【未確認】**） |
| secure input 中 | Carbon は影響を受けない（Handy の実装コメント） | `src-tauri/src/secure_input.rs` 冒頭（Handy、MIT）。実機は **【未確認】** |
| 自動リピート | delete を押し続けたとき押下通知が1回か連続か | **【未確認】**（S0。連続なら「押下中」フラグで無視する） |

### 1.2 CGEventTap との比較

| 観点 | Carbon | CGEventTap（能動） | CGEventTap（listen-only） |
|---|---|---|---|
| 許可 | なし | 入力監視＋アクセシビリティ（送信権）。入力監視だけでは能動タップが作れない（macOS 27.2 の実測の報告） | 入力監視のみ |
| 元の動作を奪う | 組み合わせ単位で奪う | コールバックで `NULL` を返せば奪える（任意の条件で） | 奪えない（cmd+delete が本来の動作も起こす） |
| 解放の検知 | 専用の通知（先離しは **【未確認】**） | keyUp と flagsChanged を直接見られ、cmd の先離しも検知できる | 同左 |
| secure input 中 | 影響なし（Handy の記述） | keyDown/keyUp が来なくなる。flagsChanged は来る | 同左 |
| 失敗モード | 他アプリと組み合わせが衝突すると登録エラー `-9878`（terahid の `HotkeyError::Os`） | 遅いコールバックや権限の変化でタップが無効化される（`tapDisabledByTimeout`）。権限を外すと入力が止まった報告もある | 同左（ただし入力は止まらない） |
| 実績 | terahid が登録まで実測 | VI の `ShortcutEventTap.swift`・Handy の handy-keys（タップ方式） | terahid の listen-only 実測（p99 375 ns、空のコールバック） |

出典: 許可の実測 https://note.com/jprabadi/n/nf7c9e1140b07?hl=en 、Apple Developer Forums https://developer.apple.com/forums/thread/857997 （27.3 beta で Accessibility の位置づけが変わる動き）・https://developer.apple.com/forums/thread/735204 、secure input と tap は Handy `secure_input.rs`・https://leopard-adc.pepas.com/technotes/tn2007/tn2150.html 、タップの無効化は https://microdoglabs.com/clipboard-cycling-in-terminals-without-accessibility 、VI の取りこぼし対策は `VoiceInk/Features/Shortcuts/Coordination/ShortcutMonitor.swift`（`onMissedRelease`）・`ShortcutTapHealth.swift`。

### 1.3 推奨

- **Carbon を主**にする。許可が少なく、secure input 中も効き、元の動作を奪う範囲が登録した組み合わせに限られる。teravoice は挿入のためにどのみちアクセシビリティ（送信権）が要るが、入力監視は要らずに済む。
- **保険**: 記録中だけ 20〜50 ms 周期で物理キーの押下状態（`CGEventSourceKeyState` 等）を見て、delete または cmd が離れていたら終了とする。この API の許可要否は **【未確認】**（S0）。許可が要るなら、保険は「記録の最大時間」と「Esc 相当の取消」に代える。
- cmd の元の動作（行削除・ゴミ箱）が失われることは、設定画面と README に明記し、既定を変えられるようにする（変更時は登録し直し）。短押しで元の動作を再送する案は、自己再発火の危険があるので v1 では採らない **【推測】**。
- 必要な許可: マイク（必須）、アクセシビリティ（合成イベントの送信と AX の利用）。入力監視は Carbon 主なら不要。

## 2. 文字の挿入の方式

### 2.1 比較表

| 方式 | 良い点 | 問題点 | 日本語 IME | secure input | 途中結果の訂正 |
|---|---|---|---|---|---|
| (a) CGEvent の Unicode 文字列（`CGEventKeyboardSetUnicodeString`） | クリップボードを触らない。キー配列に依存しない。VI・Handy・espanso が採用 | 1イベント約 20 単位まで。キーコード付きのため IME がキーとして処理する恐れ。アプリごとの取りこぼし | **【未確認】** キーコード 0x31（space）を使う実装が多く、ひらがな入力中は変換キーとして解釈される恐れ **【推測】** | 注入が届くか **【未確認】**（資料が食い違う） | backspace を別途送る。cmd 押下中は危険（§2.3） |
| (b) クリップボード＋cmd+V | 長文を1回で入れられる。IME を通らない。多くのアプリで確実 | 元の内容の退避と復元が要る。履歴ツールに残る。復元が早すぎると古い内容が貼られる。cmd+V が使えないアプリ（一部の端末）がある | IME を通らない。変換中に貼ると確定される **【推測】** | 注入が届くか **【未確認】** | 貼ったものを取り消すには別操作が要る（cmd+Z はアプリ依存）。訂正に不向き |
| (c) AX（`kAXSelectedTextAttribute` 等） | 範囲を指定して置換できる。選択範囲・前後の文脈を読める | ネイティブのテキスト欄中心。Chromium・Electron は `AXManualAccessibility` を立てないと木が無い。書き込みが黙って無効なアプリがある **【未確認】** | IME の組み立て中は確定される恐れ **【推測】** | パスワード欄は書き込み不可が普通 **【推測】** | 範囲を覚えて置換できるが、アプリ差が大きい |
| (d) 入力メソッド（IMK、marked text） | 変換中の未確定文字として入れ、確定時に置換する正統な方法。訂正に最適 | 入力ソースの1つとして追加し、利用者が切り替える必要がある。日本語 IME と同時には使えない。`~/Library/Input Methods` への配置・登録が要る。「押している間だけ」の起動と相性が悪い | 日本語 IME をやめる必要がある | 通常の入力として動く **【推測】** | 最も良い |

出典: (a) VI `Infrastructure/SystemIntegration/Paste/DirectTextTyper.swift`、20 単位の制限は https://stackoverflow.com/questions/48158421/cgeventkeyboardsetunicodestring-only-processing-up-to-20-characters 、https://github.com/enigo-rs/enigo/issues/68 、https://github.com/espanso/espanso/blob/dev/espanso-inject/src/mac/native.mm 、https://chromium.googlesource.com/chromium/src/+/HEAD/remoting/host/input_injector_mac.cc （Chromium は書記素ごとに分割）。(b) VI `.../Paste/CursorPaster.swift`・`ClipboardManager.swift`、Handy `src-tauri/src/paste_tx/macos.rs`・`clipboard.rs`、マーカーは http://nspasteboard.org/ 。(c) Apple の `kAXSelectedTextAttribute`（https://developer.apple.com/documentation/applicationservices/kaxselectedtextattribute ）、Electron の `AXManualAccessibility`（http://www.electronjs.org/docs/latest/tutorial/accessibility ）、実例 https://github.com/fongfan999/offlinemask/blob/main/docs/decisions/0126-chromium-accessibility-tree.md 。(d) https://developer.apple.com/documentation/inputmethodkit/imkinputcontroller.md 、実例 https://github.com/zoolapp/aime/blob/main/docs/architecture.md （`~/Library/Input Methods` に配置）。

### 2.2 (a) の実装上の決まり（VoiceInk の方式から。コードは写さない）

- イベントソースは `privateState`（HID の物理状態と混ぜない）。キーコードは 0x31 を使い、`flags` を空に明示し、`keyboardSetUnicodeString` で文字列を載せ、keyDown と keyUp を `cghidEventTap` へ送る（VI `DirectTextTyper.swift`）。
- 1イベント **20 UTF-16 単位まで**（VI は 20、Chromium は書記素ごと）。サロゲートペアを分割しない。チャンクの間に 10 ms 程度の間隔（VI は 10 ms）。日本語（BMP）は1文字1単位なので 1 イベント 20 文字。
- 改行・タブは別イベントで送る。VI は LF を 0x0D の Unicode で、shift を付けて「段落でなく改行」にしている。その他の制御文字は拒否している。
- 他アプリのフィルタ型タップが遅いと、投稿したイベントの順序が入れ替わる・修飾が落ちる報告がある。順序を保証するには投稿後に自前の listen-only タップで到達を待つ手がある（https://github.com/xa11y/xa11y/pull/714 ）。ただしタップを作るので S0 の実測が必要。

### 2.3 物理的に cmd を押したまま合成イベントを送るときの危険（最重要）

teravoice は **cmd を押したまま**喋るので、(a)(b) の合成イベントはすべて「cmd が物理的に押されている最中」に送られる。

1. **flags の指定**: 送るイベントの `flags` を毎回明示する。(a) は空（cmd を載せない）、(b) の cmd+V は `maskCommand` を明示（VI は cmd keyDown → V down → V up → cmd up を `maskCommand` 付きで送る。`CursorPaster.swift` の `pasteFromClipboard`）。
2. **イベントソース**: `privateState` なら物理の修飾状態を継承しない、というのが VI の前提。ただし**合成イベントが物理の cmd と合成されて cmd+文字になる可能性**は **【未確認】**。S0 の最優先項目。
3. **backspace**: cmd 押下中に delete（keycode 51）を送ると、物理 cmd と合わさって cmd+delete（行頭まで削除）になりうる。さらに自分の Carbon ホットキーが再発火しうる **【推測】**。したがって **押している間は backspace を送らない設計を既定にする**。
4. **解放直後**: ホットキーの解放通知の時点で cmd がまだ物理的に押されているかもしれない。最終挿入の前に「cmd が離れるのを最大 N ms 待つ」か、flags=0 の (a) をそのまま使う（(b) は cmd+V なので影響が少ない）。
5. **cmd+V が (b) で自然に使える**のは、cmd が既に押されているため。ただし修飾キーの down/up を余計に送ると、物理状態と食い違って cmd が「押されたまま」見える恐れがある **【推測】**。V だけを `maskCommand` 付きで送る案と、VI 方式（cmd も送る）を S0 で比べる。

### 2.4 (b) クリップボードの扱い

- 退避: すべてのアイテム・すべての型を退避する（VI の `snapshotClipboard`）。画像・ファイルも壊さない。Handy は文字列と画像のみ（`paste_tx/macos.rs`）。
- マーカー: `org.nspasteboard.TransientType`（一時的、履歴に記録しない）・`ConcealedType`（機密）・`AutoGeneratedType`（利用者が複写していない）を付ける。VI も Handy も3つを付ける。強制力はない慣習（http://nspasteboard.org/ 、https://gogenops.com/blog/clipboard-managers-and-password-managers/ ）。`org.nspasteboard.source` に自分のバンドル ID を入れる。
- 他端末への同期を避ける: `prepareForNewContents(with: .currentHostOnly)`（VI は transient 時に使用）。
- 復元: 貼った直後ではなく待ってから戻す（VI の最小待ちは 0.25 秒、`minimumClipboardRestoreDelay`）。**`changeCount` が自分が書いた時点のままのときだけ**戻す（利用者が途中でコピーしたら触らない）。Handy は `declareTypes:owner:` の遅延提供（promise）で「アプリが読んだ」ことを検知してから戻す（`pasteboard:provideDataForType:`）。この方式は確実性が高いが、実装が重い。v1 は「待ち時間＋changeCount」で足りるか S0 で確認。
- cmd+V のキーコード: キー配列によって V の位置が違う。Handy は `UCKeyTranslate` で cmd 押下時に "v" になるキーを探している（`src-tauri/src/input.rs`）。日本語 JIS・ABC 配列の利用者でも、配列が変わると 0x09 が違う文字になりうるので参考にする。

### 2.5 日本語 IME・secure input・アプリ別

| 観点 | 内容 | 確度 |
|---|---|---|
| 日本語 IME が有効 | (a) の Unicode イベントは IME を経由するかどうか、ひらがなモード・英数モードで結果が変わるか。変換中の文字列がある状態で挿入するとどうなるか | **【未確認】**（S0。最重要の実機項目の1つ） |
| secure input | `IsSecureEventInputEnabled()` で検知できる。有効な間、タップは他プロセスのキーを受け取れない（TN2150）。**注入したキーが対象の欄に届くか**は資料が食い違う（届かないとする説明と、届くとする実装の記述がある） | https://leopard-adc.pepas.com/technotes/tn2007/tn2150.html 、https://quietclip.app/blog/cgevent-keystroke-simulation/ 、https://github.com/xa11y/xa11y/pull/714 。**【未確認】** |
| パスワード欄への方針 | secure input が有効なら挿入せず通知だけにする（既定）。音声を欄に入れるのは望ましくないことが多い | **【推測】**（方針の提案） |
| Electron・ブラウザ | (a) は Chromium 系でも動く実装が多い（VI・Handy・Chromium remoting）。ただしページ側が `beforeinput` を独自処理する欄（エディタ系）で挙動が違いうる。(c) は `AXManualAccessibility` の設定が前提 | **【未確認】** |
| ターミナル | (a) が受理されるか、(b) の cmd+V がブラケットペーストで入るか。端末アプリ側の「Secure Keyboard Entry」が有効だと secure input になる | **【未確認】**（Handy は端末向けに Ctrl+Shift+V・Shift+Insert を持つが Linux/Windows 向け。`input.rs`） |
| リモートデスクトップ | VI は専用の `RemoteTextTyper.swift` を持つ（1文字ずつの遅い入力） | 参考のみ |

### 2.6 途中結果の訂正

- 認識エンジンの途中結果（partial）は後から変わる。**そのまま追記して後で消す**と backspace が必要になり、§2.3 の危険に当たる。
- 既定: **「確定した分」だけを追記**する（安定判定: 同じ接頭辞が連続 N 回の途中結果で変わらなかった範囲、または認識器が確定を返した区間）。未確定の末尾は小さな浮遊パネル（非活性・クリック透過）に出す。VI・Handy も途中結果は**画面表示のみ**で、貼るのは最終結果（VI: `VoiceInkEngine.swift` の `partialTranscript` は `*RecorderView` の表示にだけ使われる。Handy: `actions.rs` の貼り付けは最終テキスト。どちらもコードを読んだ範囲での確認）。
- 厳密に「押している最中からカーソル位置へ」を満たすための段階案: A) 追記のみ（既定）→ B) 末尾の訂正を許す（backspace を、cmd が物理的に離れている条件でだけ。もしくは (c) の範囲置換）→ C) IMK（(d)）で未確定文字として入れる。B・C は S0 の結果で判断する。

## 3. 既存の実装

| 項目 | VoiceInk | Handy |
|---|---|---|
| ライセンス | **GPL-3.0**（`LICENSE` の冒頭が GNU GPL Version 3）。コードは写さない | **MIT**（`LICENSE`）。ただし依存（Tauri・enigo・handy-keys 等）の版・ライセンスは別途確認 **【未確認】** |
| 言語・基盤 | Swift（AppKit/SwiftUI） | Rust＋Tauri（`src-tauri`） |
| ホットキー | CGEventTap を専用スレッドに（`Features/Shortcuts/Coordination/ShortcutEventTap.swift`・`ShortcutMonitor.swift`）。keyDown/keyUp/flagsChanged を見る。解放の取りこぼし回復（`onMissedRelease`）、タップの健全性監視（`ShortcutTapHealth.swift`） | 2方式。handy-keys（タップ方式）と tauri global-shortcut（Carbon）（`src-tauri/src/shortcut/`）。押下／解放の両方で動く（`handler.rs`・`handy_keys.rs` の `HotkeyState::Pressed`）。secure input 中はタップが死ぬので Carbon 側へ影武者登録（`secure_input.rs`） |
| 挿入 | 4方式を選べる（`PasteMethod.swift`）: 既定=クリップボード＋cmd+V、AppleScript、直接タイピング（Unicode 20 単位）、リモート用。復元は設定で切替 | クリップボード＋cmd+V（enigo、V のキーコードを配列から解決、修飾を 100 ms 保持）、直接入力（enigo のテキスト）、遅延提供つき「確実な貼り付け」（`paste_tx/macos.rs`） |
| ストリーミング | 途中結果は録音パネルに表示（`LiveTranscriptView`）。貼り付けは最終結果（確認した範囲） | ストリーミング対応モデルでは途中結果をオーバーレイに表示（`actions.rs` の `should_use_streaming_overlay`）。貼り付けは最終結果の貼り付けスレッド |
| マイク | CoreAudio の AUHAL を直接（`Infrastructure/Audio/CoreAudioRecorder.swift`、既定の入力デバイスを変えない） | `AlwaysOn`／`OnDemand` を設定で切替（`managers/audio.rs`）。CoreAudio の開閉が遅いことをコメントに明記 |

示唆: **どちらも「押している最中に欄へ入れる」ことはしていない**（途中結果は別表示）。teravoice の要件は先行例より厳しいので、S0 の実機確認が重要。

## 4. 流用元（自作）

### 4.1 terahid（`~/Github/terahid`、MIT OR Apache-2.0）

| 流用するもの | ファイル・関数 | 使い方・要修正点 |
|---|---|---|
| Carbon ホットキー | `crates/terahid-mac/src/hotkey.rs`: `register_hotkey`・`on_hotkey`・`HotkeyRegistration::unregister`・`HotkeyError` | **解放(kind 6)が無い**（`KIND_HOTKEY_PRESSED` のみ）。種別リストに 6 を足し、`GetEventKind`（現状 `ffi.rs` に宣言なし）で押下／解放を分ける。`Shared` 依存を外して、押下・解放のコールバックにする |
| FFI 宣言 | `crates/terahid-mac/src/ffi.rs` | Carbon・CGEvent・AX の宣言は流用可。`CGEventKeyboardSetUnicodeString`・`CGEventSetFlags`・`CGEventSourceKeyState`・`IsSecureEventInputEnabled`・`GetEventKind` は無いので足す |
| 許可の判定・案内 | `crates/terahid-mac/src/permissions.rs`: `state`・`request`・`ACCESSIBILITY_PANE`・`INPUT_MONITORING_PANE` | 判定はダイアログなし、`request` だけがダイアログを出す設計。マイク許可（`AVCaptureDevice` の認可状態）と `Privacy_Microphone` の URL を足す |
| タップのスレッド | `crates/terahid-mac/src/input.rs`: `start_input`・`run_input`・`tap_callback` | Carbon 主なら不要。CGEventTap の保険や到達待ちタップを作るときの雛形 |
| キー表 | `crates/terahid-mac/src/keymap.rs`: `carbon_modifiers`（cmdKey=256 等）・仮想キー 51（Backspace）の表 | `carbon_modifiers` は流用。teravoice は生のキーコード（51）で足りる |
| メニューバー常駐 | `crates/terahid-app/src/ui.rs`: `run`（`Accessory`、`NSStatusItem`、`define_class!` の `Controller`、`menu_needs_update`）・`refresh` | 骨格をそのまま流用。メニューに状態・許可・設定を開く・終了 |
| 起動・終了 | `crates/terahid-app/src/run.rs`: `main`・`block_signals`・`spawn_signal_thread`・`finalize`（3 秒で `_exit`）・`register_hotkeys`・`reload_config` | シグナルを別スレッドで受ける・終了の唯一の経路・固まっても強制終了、は流用。設定の再読込はファイル＋通知（設定画面を別プロセスにする場合に使う） |
| .app の組み立て | `scripts/bundle.sh` | 名前・バンドル ID を差し替え、`Info.plist` に **`NSMicrophoneUsageDescription` を足す**（現状なし）。`LSUIElement`、署名（証明書があれば Apple Development、無ければアドホック）、`--install` は流用 |
| CI | `.github/workflows/build-macos.yml` | 名前を差し替えれば流用（test・clippy・bundle・ditto で zip・upload）。ローカルではビルドしない規約に合う |
| 実測 | `docs/measurements.md`・`docs/tech-candidates.md` | 4.3 に転記 |

### 4.2 mouse-dict-ocr（`~/Github/mouse-dict-ocr`、MIT OR Apache-2.0）

| 流用するもの | ファイル・関数 | 使い方 |
|---|---|---|
| 許可の案内 | `src/permissions.rs`: `Status::current`・`request_missing`・`open_settings`・`show_missing_permissions_alert` | 日本語の `NSAlert`（足りない許可の一覧→システム設定を開く）。メニューバーアプリは Finder から起動すると端末が無いので窓で案内する、という設計。警告中だけ `Regular` にして終了後 `Accessory` に戻す |
| ログイン時の起動 | `src/login_item.rs`: `set_enabled`（`objc2-service-management` の `SMAppService::mainAppService`） | そのまま流用。バンドル化された .app でのみ有効 |
| 設定の UI | `src/menubar.rs`: `install`・`open_settings`・`close_settings`・`popover`（遅延生成）・`show_context_menu` | 設定を `NSPopover` に載せ、**同一プロセス**で開く方式の実例。別プロセス案に切り替える場合は UI 部品（`build_settings_view` の NSPopUpButton・チェックボックス）だけ流用 |
| 設定の保存 | `src/config.rs`（`NSUserDefaults`） | 別プロセスにするなら共有できる（同じバンドル ID） |
| .app の組み立て・CI | `packaging/build_app.sh`・`.github/workflows/build-macos.yml` | アイコン生成が `swift packaging/icon.swift` に依存（Swift が必要）。terahid の `bundle.sh` のほうが汎用 |

### 4.3 GUI のメモリと起動の実測（terahid の S0。`~/Github/terahid/docs/measurements.md` §1。8 コア・8 GB の Mac、負荷平均 5〜16 の高負荷下、macOS 27.2.1）

| 項目 | objc2（AppKit 直接） | Swift＋Rust（AppKit） | GPUI |
|---|---|---|---|
| 常駐（窓なし）の phys_footprint | 11.7 MB | 11.6 MB | 12.0 MB |
| 入力欄つきのパネルを出した後（キーあり／なし） | 22.8 MB／14.6 MB | 23.3 MB／15.8 MB | 25.8 MB／21.4 MB |
| 閉じて 2 秒後（キーあり） | 21.7 MB | 22.5 MB | 23.0 MB |
| 起動からメニューバーが出るまで（1 回） | 532 ms | 1,240 ms | 465 ms |
| バイナリ | 0.41 MB | 0.45 MB | 3.88 MB |

- Tauri 2 は空の窓 70.9 MB（WebKit の子プロセス込み、過去の実測。`docs/tech-candidates.md`）。SwiftUI 単体の実測は **なし**（teraviewer の試作で空の窓 22.5 MB という過去値のみ。条件が違うので横並びにしない）。
- 値は高負荷下で、時間はぶれが大きい。メモリのほうが信頼できる、と terahid の記録にも書かれている。

### 4.4 設定画面: 別プロセス vs 同一プロセスで窓を解放

| 観点 | 別プロセス（`teravoice --settings`、閉じたら終了） | 同一プロセス（窓を作って閉じたら解放） |
|---|---|---|
| 閉じた後のメモリ | OS が全部回収。常駐は 11〜12 MB 級のまま | **閉じても戻らない**（上表: 開く前 14.6 MB→閉じて 2 秒後 14.4 MB のキーなし、キーあり 22.8→21.7 MB）。AppKit のテキスト入力基盤が残る。長時間後は **【未確認】** |
| 実装の手間 | 設定の共有（ファイルか `NSUserDefaults`）と再読込の通知が要る。起動・終了の管理が増える | 単純。mouse-dict-ocr の `menubar.rs` がそのまま使える |
| 設定窓の起動の速さ | プロセス起動分（terahid の実測で最小 185 ms〜、高負荷時は 2 秒超）。体感を実機で確認 | 速い |
| 許可 | 同じバンドル ID なので許可は共通。ただし別プロセスが `AXIsProcessTrusted` を問い合わせると状態の見え方が変わるか **【未確認】** | 1 プロセス |
| 障害の影響 | 設定が落ちても常駐に影響なし | 設定の不具合が常駐（ホットキー）に波及 |

**推奨: 別プロセス**。理由は「常駐時に GUI のリソースを解放する」要件を確実に満たすのが別プロセスだけで、同一プロセスは測定上、閉じても約 8〜9 MB が戻らないため。設定の保存は `NSUserDefaults`（同じバンドル ID）かファイル＋ SIGHUP／`NSDistributedNotificationCenter` で通知。常駐側の「メニューを開く」「許可の案内」は軽い `NSMenu` だけにとどめ、許可の案内の `NSAlert` も設定プロセス側で出す。

## 5. マイクの取り込み

| 案 | 良い点 | 問題点 | 開始の遅れ |
|---|---|---|---|
| cpal（Rust、CoreAudio ホスト） | 純 Rust・依存が軽い。v0.18.0（2026-06-06）で CoreAudio は `play()` を明示するまで開始しない。macOS のタイムスタンプに端末の遅延を含めた | 内部で AUHAL を使う。デバイス選択・形式変換は自前。Info.plist に `NSMicrophoneUsageDescription` が要る | 実測なし **【未確認】** |
| AVAudioEngine（`objc2-avf-audio`） | 高水準。形式変換・ノード | `inputNode` へのアクセスが同期ディスパッチで、バックグラウンドで 2 秒超ブロックした報告（メインスレッドから呼ばない）。Bluetooth 入力で経路変更が連鎖する報告 | built-in で `start()` が約 126 ms の報告、Bluetooth で 573〜1002 ms |
| CoreAudio の AUHAL 直叩き | 最小のオーバーヘッド。VI が採用（既定の入力デバイスを変えない） | unsafe な FFI が多く、実装量が最大 | 実測なし **【未確認】** |

- 出典: cpal の変更履歴 https://github.com/RustAudio/cpal/blob/v0.18.0/CHANGELOG.md 、ソース https://docs.rs/crate/cpal/0.15.0/source/src/host/coreaudio/macos/mod.rs 、AVAudioEngine の遅れ https://github.com/altic-dev/FluidVoice/issues/752 ・https://github.com/google-gemini/jot-gemini-transcribe-macOS/blob/main/docs/design/latency-audit-2026-08-19.md （HAL の立ち上がりが 21.3 ms 以上、通常 100 ms 前後）、メインスレッドのブロック https://github.com/vellum-ai/vellum-assistant/commit/af54832f7e38d684507b83fc249fc46e75462588 、VI `Infrastructure/Audio/CoreAudioRecorder.swift`、Handy `src-tauri/src/managers/audio.rs`。
- **遅れとオレンジ表示のトレードオフ**: 押していない間にマイクを開けば遅れはほぼ 0 になるが、オレンジの録音インジケータが出続ける。第三者の報告では、マイクのハードウェアがしばらく使われないと次の開始が 2〜5 秒かかることがある（https://github.com/drewburchfield/macos-mic-keepwarm 、1つの出典。**M1 での再現は【未確認】**）。teravoice の方針は「押していない間は開かない」なので、**押した時に開き、立ち上がるまでの先頭（約 100 ms 以上）を失うことを受け入れる**。緩和: 押下の合図音・表示で「録音中」を知らせ、立ち上がり後に喋り始めてもらう。解放後は 200〜300 ms 余分に録って語尾の切れを防ぐ **【推測】**。
- マイクの許可（TCC）は .app のバンドル単位。初回の許可ダイアログは利用者の操作で出す。ad-hoc 署名だと作り直すたびに聞き直される（terahid の `bundle.sh` のコメント）。
- 推奨: **cpal を第一候補**にして S0 で「押下→最初のサンプル」を測る。許容外なら AUHAL 直叩き（VI 方式）。AVAudioEngine は遅れと呼び出しスレッドの制約で第二候補。

## 6. 推奨案（まとめ）

| 領域 | 採用 | 理由 |
|---|---|---|
| ホットキー | Carbon（押下・解放）＋記録中のキー状態ポーリングの保険 | 許可が少ない。secure input 中も効く（Handy の記述）。先離しは S0 で確認 |
| 挿入（主） | (a) Unicode イベント、20 単位、flags=0、private ソース、10 ms 間隔、追記のみ | クリップボードを汚さない。先行例が採用 |
| 挿入（代替） | (b) クリップボード＋cmd+V（Transient/Concealed/AutoGenerated、changeCount 保護、0.25 秒以上待って復元、`.currentHostOnly`） | IME 経由で問題が出るアプリ向けの逃げ道。アプリごとに切替 |
| 補助 | (c) AX は読み取り（選択範囲・文脈）と、対応アプリでの置換のみ | アプリ差が大きいので主にしない |
| 不採用 | (d) IMK | 日本語 IME と両立しない。入力ソースの切替が前提 |
| 途中結果 | 確定分だけ追記＋未確定は浮遊パネル（段階案 A→B→C） | cmd 押下中に backspace を送れないため |
| 設定画面 | 別プロセス（閉じたら終了）。AppKit（objc2） | 常駐時のリソース解放を確実に |
| マイク | cpal（押した時に開く）、遅ければ AUHAL | 方針（押さない間は開かない）と軽さ |
| 許可 | マイク、アクセシビリティ（合成イベントの送信・AX）。入力監視は原則不要 | Carbon 主 |

## 7. S0 で実機で確かめる項目（利用者の立ち会いが要るものは★）

優先順（上ほど設計を左右する）。テストは**安全な入力欄（捨てても良いメモ）で行い、行頭削除で消えて困る内容を開かない**。

1. ★cmd 押下中に (a) を送ったとき、文字がそのまま入るか、cmd+文字として解釈されるか（TextEdit・Safari・Chrome・VS Code・ターミナルで）。`privateState` と `combinedSessionState` で比較。
2. ★cmd 押下中に backspace（flags=0）を送ると何が起きるか（行削除になるか、自分のホットキーが再発火するか）。**1 文字だけ入った捨てのメモで**。
3. ★日本語 IME（ひらがな・英数）が有効なときの (a)。space（0x31）の扱い、変換中の文字列がある状態での挿入、全角／半角。
4. ★Carbon で cmd+delete を登録: 押下・解放の通知回数、自動リピート、**cmd を先に離したとき**・delete を先に離したときの解放通知、元の動作（テキスト欄・Finder）が奪われることの確認、既存アプリ（Raycast 等）との衝突。
5. ★Zed など自描画アプリ・端末・Electron で Carbon が発火するか。
6. (a) の 20 単位の境界（20・21 文字、サロゲート、改行・タブ）と、アプリごとの取りこぼし・順序。10 ms 間隔の最小値。
7. (b) の復元: 待ち時間ごとの成否（Electron・Safari・端末）、changeCount 保護、履歴ツール（Maccy 等）に残らないか、画像・ファイルが壊れないか。
8. secure input（パスワード欄）: `IsSecureEventInputEnabled` の検知、注入が届くか、Carbon が発火するか。端末の Secure Keyboard Entry。
9. (c) AX: 対応アプリと `AXManualAccessibility` の効果、書き込みが黙って無効になるアプリの一覧。
10. マイク: cpal・AVAudioEngine・AUHAL で「押下→最初のサンプル」を各 20 回（アイドル直後・連続）。内蔵・Bluetooth。ハードウェアの休止（数秒の遅れ）が M1 で出るか。
11. 記録中のキー状態ポーリング（`CGEventSourceKeyState`）が許可なしで使えるか。
12. 常駐の footprint（Carbon＋NSStatusItem＋cpal 未起動）と、別プロセスの設定窓の起動時間（空いた Mac で）。許可が別プロセスでも共通か。
13. 合成イベントが他アプリのフィルタ型タップ（Karabiner・BetterTouchTool 等）と共存するか（順序の入れ替わり）。

## 8. 付記

- VoiceInk は GPL-3.0 のため**コードは写していない**。方式（API の組み合わせ・定数）は事実として参照したが、実装は自作する。Handy は MIT。
- 取得した他者のソースは `$TMPDIR` 下の新しい空フォルダに浅い clone をして読んだだけで、変更・ビルド・実行はしていない。
- 本書は S0 前の調査で、個人の設定値・機器名・実名・絶対パスを含めていない。
