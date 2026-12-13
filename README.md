# PickWeave 0.2.0 — Rust で作るギター → MIDI

Real-time guitar-to-MIDI VST3 for Windows x64, written in Rust. No hex pickup required. Experimental, MIT licensed.

普通のギターのクリーンな音声をリアルタイムで MIDI に変換する試作プラグインです。専用ピックアップは不要です。弦を離したときに鳴る開放弦を抑えつつ、弱いピッキングを拾うことを目指しています。音が密なコードや静かな指弾きでは、誤発音や取りこぼしがあります。

**[Windows x64 版をダウンロード](https://github.com/Kansoku111/PickWeave/releases/download/v0.2.0/PickWeave-0.2.0-win-x64.zip)** · [比較音源とリリース情報](https://github.com/Kansoku111/PickWeave/releases/tag/v0.2.0) · [使い方](使い方.txt)

![PickWeave の操作画面](docs/PickWeave.png)

## 使い始める

1. ZIP を展開し、まず通常版の `PickWeave.vst3` フォルダーを丸ごと、ホストが読み込む VST3 フォルダーに置きます。DAW で再スキャンしてください。
2. ギターのオーディオトラックに通常版を挿し、歪みや残響をかける前の音を入力します。音量を下げ、`Piano / Preview` で試してください。内蔵音は確認用の簡易シンセです。
3. 外部音源で鳴らす場合は、そのトラックの MIDI 入力に PickWeave を選びます。プラグインのイベント出力に対応するホストが必要です。Studio One 6 での接続は未確認です。

## ライセンス

Plugin Research Lab が制作したコード、学習スクリプト、同梱の学習済みモデル、比較用の合成音源は [MIT License](LICENSE) で提供します。依存ライブラリは各ライセンスに従います（Windows 版 ZIP の `THIRD_PARTY_NOTICES.txt` 参照）。評価用の GuitarSet は同梱せず、別ライセンスです。VST は Steinberg Media Technologies GmbH の登録商標です。

## 同梱プラグイン

| バンドル | DAW 表示名 | 種類・音声入力 | VST3 クラス ID |
|---|---|---|---|
| `PickWeave.vst3` | Rust PickWeave Guitar MIDI | `Fx\|Tools`、メイン | `C2748D63F4054BA990C71A5ECE57E961` |
| `PickWeaveSC.vst3` | Rust PickWeave SC | `Instrument\|Synth`、サイドチェーン | `B657C103BCAD43DDBE12CF709F8D57F1` |

通常版は 0.1.0 と同じ ID・パラメーター・保存形式。旧版とは判定結果が変わるため、差し替え前にバックアップを推奨。SC は同じ解析器を使う別 ID の任意の代替版。両方を直列に使うものではない。

## ビルドと検査

このフォルダーで PowerShell 7、Rust 1.99.1 x86_64-pc-windows-msvc、MSVC リンカー、Windows SDK を使用。VST3 本体（解析、推論、簡易シンセ、画面）は Rust。モデルはバイナリに埋め込み、使用時に Python、GPU、通信は不要。描画・Win32 コードも `src/editor/` に含む。

```powershell
cargo fmt --all -- --check
cargo clippy --all-targets --locked -- -D warnings
cargo clippy --all-targets --locked --features sidechain -- -D warnings
cargo test --all-targets --locked
cargo test --all-targets --locked --features sidechain
./tools/build.ps1    # -Validator <validator.exeの絶対パス> も可
cargo test --locked --test host load_bundle -- --ignored --nocapture
cargo test --locked --features sidechain --test host load_bundle -- --ignored --nocapture
./tools/package.ps1  # 両版をビルド・検査して同梱。-Validator も可。ライセンス収集に Python 3 を使用
```

- `target/bundle/` に2バンドルを生成。検査・梱包には既定のローカル `target` を使う。
- `試作版/PickWeave-0.2.0-win-x64.zip` に両版、説明書、ライセンス。同階層に通常版の実装画面 `PickWeave-0.2.0.png` と次の試聴 WAV（Git 管理外）。各 WAV 内のゲインは共通。出力は実際の通常版バンドルの Piano / Preview で、イベントは未編集。
- `PickWeave-0.2.0-Weak-vs-Leak.wav`（12秒）：前半6秒は合成ギター入力、後半6秒は同じ入力での変換結果。D、G、B 弦の順で各2回。各組とも1回目は弱く弾き直し、2回目はミュート漏れ。どちらも先頭100 ms の RMS が先行音より15 dB 小さい。後半は各組「2音、1音」となり、MIDI 番号は 53,50 / 53、58,55 / 58、62,59 / 62。
- `PickWeave-0.2.0-Guard-0-vs-62.wav`（10秒）：同じ合成入力で前半5秒は Guard 0%、後半5秒は62%。狙いは各9音、実発音は18音、9音。

## 仕組みと制約

1. `src/spectrum.rs`：アンチエイリアス処理後 12 kHz、5 ms ごとに直近27 ms と68 ms をFFT。53候補ごとに倍音周辺と分数倍音を使った 112 → 64 → 32 → 2 のネットで音の存在と発音候補の強さを推定。窓は過去だけで、68 ms 分が満たされる前にも判定する。
2. `src/gesture.rs`：別のネットで直近45 ms の波形と1～3階差分の RMS・ピークの変化を解析。5 ms 刻みの9区間を音量基準で正規化し、直近6判定の最大値を使う。これは新たに弦を弾いた手掛かりで、音高・演奏者の意図を直接出すものではない。
3. `src/fretboard.rs`：標準6弦、0～24フレットで音高順の弦割り当てを列挙。低いポジション、指の広がり、鳴り続ける弦の維持から候補を1つ選ぶ。押弦音が弱まった直後に対応する開放弦が出ると、ピックの根拠がない限り抑える。単音では隣の弦で弾いた可能性も見る。弦の交差、変則チューニング、カポ等の推定はない。弦別信号への分離ではなく、発音可否を補う情報に限る。
4. `src/engine.rs`：各音の6倍音の同時上昇、減衰、音高の連続移動を追う。安定した1～2音の上で新しいピックと音高の両方に根拠があれば、直前の強音による弱音の抑制を緩める。単音連打では周期の一時的な崩れと回復を調べる。Sax は単音、連続的なベンドと半音移動を区別。Piano / Strings は最大6音で、押さえ替えの際は消音済み・消失した声部を優先して入れ替える。
5. `src/learn.rs`：ミュート5秒＋演奏25秒の統計で入力の下限、強弱基準、共振しやすい開放弦を補正する。再学習ではない。`PWV1` は8パラメーター、補正、バイパスを含む41バイト。音声は保存しない。Learn 成功と Clear はエディター側から、対応ホストに `IComponentHandler2::setDirty` を通知する。
6. `src/lib.rs` / `midi.rs`：32-bit float、モノ→モノ / ステレオ→ステレオ。SC は既定で非アクティブな Aux 入力で、モノ→ステレオにも対応。どちらもイベント出力1バス、チャンネル1。検出サンプルに NoteOn / Off、必要時に LegacyMIDICCOut を配置。拒否された Off・ベンド復帰は再送。パラメーターはブロック単位で反映。固定の先読み補償は0、試聴リリースを含むテール1.55秒。検出時間がゼロという意味ではない。

## 再現用ツール

```powershell
# モデルの再生成は任意。既存バイナリを上書きせず比較する例
New-Item -ItemType Directory -Force work | Out-Null
python tools/train.py --out work/retrained.bin
python tools/gestures.py --out work/check-gesture.bin
Get-FileHash model/gesture.bin,work/check-gesture.bin
# 実録を使う場合のみ必要な6クリップと注釈を取得。ID の指定も可
python tools/guitarset.py
cargo build --locked --release --example trace
python tools/score.py
python tools/check_gestures.py --varied
python tools/check_gestures.py --mode 1 --guard 62
```

- 両評価スクリプトは `--exe` で別ビルドを選べる。旧版の測定には 0.1.0 の Release 版 `examples/trace.exe` を `work/trace-v1.exe` に保存して同じ入力を使用した（旧版の実行ファイルは同梱していない）。測定は NumPy と soundfile、再学習には PyTorch、追加モデルには SciPy も必要。この環境は Python 3.13、NumPy 2.5.3、SciPy 1.18.1、PyTorch 2.15.0+cpu。
- `model/intent.bin`：0.1.0 と同一。自作合成48,000フレーム、seed 17、検証6%、18エポック。学習時の音量帯に偏りがあり、意図の単独判定には使わない。37,256 bytes、SHA256 `16D5F881203D5F025E6CD0F8F64D90C06734B1616F5D846BA88052F10BD7C003`。
- `model/gesture.bin`：72 → 48 → 16 → 1。自作合成80,000区間、seed 1227、検証8%、32エポック。両クラスとも弦の相対振幅は −27～+3 dB から同じ方法で抽選。鳴り方、ピック雑音、離弦雑音、別弦、ハムを変化させる。訓練の振幅は過渡音を加える前の値。ピック雑音と立ち上がりにはクラス差があり、実際の演奏意図のラベルではない。合成検証6,400区間、単独で閾値0.7なら適合率88.7%、再現率45.4%。最終のノート検出率とは異なる。17,220 bytes、SHA256 `C226D9BDE1F7DBFDF53B0DCCB5121228EB4AF19E41185E114606CB5834EB795A`。この環境で再生成一致を確認。双方とも little-endian f32。実録や他製品のコード・モデルは学習に使っていない。

## 測定（2026-12-13）

Windows x64。特記以外は Piano、Guard 62%、Learn なし。合成単音45種（48 kHz、E2～C6）の入力開始→NoteOn は10～40 ms、中央値15 ms。機器、バッファー、音源の遅延は別。Release 解析器単体で下記6録音を処理した際の実時間比は一例で0.65～0.91%。DAW の CPU 表示ではない。

### 同じ音量での弱音と離弦の比較

`check_gestures.py` は訓練とは別の波形生成器。押弦音（3または5フレット）の開始218 ms 後に同じ弦の開放音を重ねる。開放音の音高・時刻・長さと、ピック雑音込みの先頭100 ms の RMS を条件間で一致させる。6弦 × 2運指 × 4段階（−6、−12、−18、−24 dB）で各48回。弾き直しは1.5 ms の立ち上がり＋短い雑音、共振は約28 ms、急な離弦は1.5 ms で雑音なし。表は該当開放音が±50 ms 以内に出た回数（括弧は50 ms 超～210 ms 未満の遅い発音）。共振・急な離弦は小さい方が良い。

| 条件 | 0.1.0 | 0.2.0 | 0.2.0、Guard 90% |
|---|---:|---:|---:|
| 弱く弾き直す | 12 (+0) | 39 (+2) | 31 (+2) |
| 共振 | 11 (+1) | 2 (+0) | 2 (+0) |
| 急な離弦 | 13 (+0) | 4 (+0) | 1 (+0) |
| 別弦を保持＋弱く弾き直す | 16 (+2) | 28 (+3) | 21 (+1) |
| 別弦を保持＋共振 | 11 (+2) | 5 (+1) | 4 (+1) |
| 別弦を保持＋急な離弦 | 16 (+2) | 8 (+1) | 5 (+1) |

- 弾き直しをレベル順に見ると各12回中 12 / 12 / 10 / 5、別弦保持時 10 / 11 / 6 / 1。Sax では単独時に弾き直し33、共振0、急な離弦2。入力が同じなら意図だけを区別できない。
- `--varied` では相対レベル −21～−7 dB、入力レベル、ピック強度等を変える。単独の各96回中、強いピック雑音は 17→67、弱い雑音は 18→31、漏れは 15→3。**雑音なしで素早く立ち上がる音を意図した音とみなすと 18→3 と悪化**する。Guard 25% ならこの音は70回拾う一方、漏れも68回出る。実際の指弾きの精度は未測定。
- 連続半音は24→48 / 48、同音連打（A3、6・10・14回/秒を各5秒）は各1音→30 / 50 / 70音で余分なし。6音のコード切り替え（弦間19 ms、同じ形の反復を含む）は33→41 / 96、余分48→33。旧来の合成音階＋弱い開放弦では両版とも64 / 64、余分4。0.2.0 の Guard 0% / 90% では余分66 / 0。

### 実録の発音時刻と音高

`score.py` で注釈を最も近い MIDI 音高に丸め、同音高・開始差±50 ms 以内で一対一に照合。正解は音として記録された発音で、演奏者がミュートしたかった音のラベルではない。「余分」には重複や時間ずれも含む。長さ、強弱は採点しない。表は一致 / 余分。

| GuitarSet ID | 注釈数 | 0.1.0 | 0.2.0 | 0.2.0、Guard 90% |
|---|---:|---:|---:|---:|
| 00_BN3-154-E_solo | 101 | 73 / 25 | 76 / 26 | 76 / 19 |
| 01_SS2-107-Ab_comp | 261 | 180 / 133 | 181 / 133 | 174 / 109 |
| 02_Jazz1-130-D_solo | 110 | 69 / 21 | 81 / 37 | 74 / 33 |
| 03_Rock2-85-F_comp | 260 | 162 / 79 | 164 / 72 | 156 / 56 |
| 04_Funk1-114-Ab_comp | 232 | 145 / 156 | 149 / 144 | 148 / 114 |
| 05_Rock3-148-C_solo | 61 | 56 / 2 | 56 / 2 | 56 / 2 |
| 合計 | 1,025 | 685 / 416 | 707 / 414 | 684 / 333 |

調整に使ったのは 00・01・03・05。解析の調整を終えてから追加した別の奏者の 02・04 を合わせると、一致は214→230、余分は177→181。特に Jazz は音を多く拾う反面、余分も増える。全6本の適合率は62.2→63.1%、再現率は66.8→69.0%。単音専用の Sax でソロ3本だけを採点すると一致124→152、余分36→54。合成試験の改善率を実演に当てはめることはできない。

実録は Xi ほか [GuitarSet](https://doi.org/10.5281/zenodo.3371780)（[CC BY 4.0](https://creativecommons.org/licenses/by/4.0/)）の `audio_mono-pickup_mix`（アコースティックギターの各弦ピックアップを混合）と `note_midi` 注釈。WAV と抽出注釈は `work/` にのみ置き、配布物と比較 WAV には含めない。

## ホスト検査の範囲

両版とも Steinberg VST3 Validator 47/47。`load_bundle` はビルドしたバンドルを直接開き、クラス ID、バス、モノ・ステレオ、ノート、ベンド、CC2、バイパス、イベント拒否後の再送、非表示の親 HWND へのエディター再アタッチとクリックを検査。別のインプロセステストで `process()` のヒープ操作を監視する。外部音源のトラックにイベントが届くかどうかはホスト側にも依存する。

Studio One 6.6.4 の通常の設定や VST3 検索先を変えないため、本体での接続は未確認。[Jam Origin の DAW 設定例](https://www.jamorigin.com/docs/daw/)は他製品の接続例。[PreSonus のサイドチェーン資料](https://support.presonus.com/hc/en-us/articles/8994977673869-Vocoder-Sidechain-Does-Not-Work-Unless-Low-Latency-Monitoring-is-Disabled)には低レイテンシーモニターとの制約が報告されている。いずれも PickWeave の動作保証ではない。実際のギターをつないだ試奏と MIDI Guitar 2 との同一入力比較は未実施。
