# pyoxisynth

[oxisynth](https://crates.io/crates/oxisynth)（純 Rust 製の SoundFont 2 対応 MIDI シンセサイザ）を Python から使うための PyO3 バインディングです。

SoundFont (`.sf2`) を読み込み、MIDI イベントを送って、ステレオ 32bit float の PCM を生成できます。

## 背景

FluidSynth（CLI および pyfluidsynth）には、新規追加・上書きされた SF2 プリセットに対するジェネレータ変更（gain、エンベロープ release など）が合成時に適用されない不具合があります。このプロジェクトでは、実際の DAM 再生と同じエンジンである oxisynth で検証できるように、このバインディングを用意しました。

## 必要環境

- Python 3.8 以上（`pyproject.toml` の `requires-python`）
- Rust ツールチェーン（ソースからビルドする場合）
- [maturin](https://github.com/PyO3/maturin) 1.15 以上 2.0 未満

## ビルドとインストール

仮想環境を作成し、その中にビルドしてインストールする場合（リポジトリ直下で実行）:

```powershell
uv venv
.venv\Scripts\activate
uv pip install maturin
maturin develop --release
```

（`maturin develop` は仮想環境の中で実行する必要があります。）

wheel を作成する場合:

```powershell
maturin build --release --out dist
```

`dist/` に生成された wheel を `pip install` / `uv pip install` でインストールできます。

## 使い方

```python
import numpy as np
from pyoxisynth import Synth

synth = Synth(sample_rate=44100.0, gain=0.5)
synth.load_soundfont("Yamaha_XG_Soundset.sf2")

# チャンネル 0 に、バンク 0・プリセット 0（Acoustic Grand Piano）を割り当て
synth.program_select(0, 0, 0)

# C4 を velocity 100 で鳴らし、1 秒分をレンダリング
synth.note_on(0, 60, 100)
pcm = synth.write(44100)

# 'bytes' を float32 のステレオ配列 (N, 2) に変換
audio = np.frombuffer(pcm, dtype="<f4").reshape(-1, 2)

synth.note_off(0, 60)
```

`write()` は呼び出しごとに指定フレーム数分の音声を生成して返すため、ストリーミング再生では任意のブロック長で繰り返し呼び出せます。

## API

### `Synth(sample_rate=44100.0, gain=0.5, midi_channels=16, reverb_active=True, chorus_active=True, polyphony=256)`

シンセサイザのインスタンスを生成します。

| 引数 | 型 | 既定値 | 説明 |
|---|---|---|---|
| `sample_rate` | float | `44100.0` | 出力サンプルレート (Hz) |
| `gain` | float | `0.5` | 全体ゲイン |
| `midi_channels` | int | `16` | MIDI チャンネル数 |
| `reverb_active` | bool | `True` | リバーブを有効にする |
| `chorus_active` | bool | `True` | コーラスを有効にする |
| `polyphony` | int | `256` | 同時発音数（ボイス）の上限（1〜65535）。上限に達すると優先度の最も低いボイスが奪われ、発音直後のボイスは優先度が低いため、密なパッセージで新しいノートが欠けることがあります。 |

### 音色の読み込み・選択

| メソッド | 説明 |
|---|---|
| `load_soundfont(path: str)` | SF2 ファイルを読み込み、アクティブなフォントにします。1 インスタンスにつき 1 フォントのみ扱い、再度呼ぶと置き換えます。 |
| `program_select(channel, bank, preset) -> bool` | チャンネルの (bank, preset) を直接指定します。CC0 の 7bit 制限を受けないため、`bank=128`（GM ドラム）なども指定できます。該当プリセットがない場合は例外ではなく `False` を返します。 |
| `program_change(channel, program_id)` | 通常の MIDI Program Change を送ります。 |

### MIDI イベント

| メソッド | 説明 |
|---|---|
| `note_on(channel, key, vel)` | ノートオン |
| `note_off(channel, key)` | ノートオフ |
| `control_change(channel, ctrl, value)` | コントロールチェンジ |
| `pitch_bend(channel, value)` | ピッチベンド（`value` は 14bit、中心値 8192） |
| `channel_pressure(channel, value)` | チャンネルプレッシャー |
| `poly_pressure(channel, key, value)` | ポリフォニックキープレッシャー |
| `all_notes_off(channel)` | チャンネルのノートをリリース |
| `all_sound_off(channel)` | チャンネルの音を即座に止める |
| `system_reset()` | シンセ全体をリセット |

### 音色パラメータ（XG 相当の調整用）

| メソッド | 説明 |
|---|---|
| `set_gen(channel, generator, value)` | SF2 2.01 のジェネレータ（セクション 8.1.3 の ID）をチャンネル単位で加算的に変更します。FluidSynth の `fluid_synth_set_gen` と同じ番号体系です。 |
| `set_pitch_wheel_sensitivity(channel, semitones)` | ピッチベンドの範囲（半音単位）を設定します。 |
| `set_tuning(channel, cents)` | 128 要素（キーごと）のチューニング（セント）を設定します。要素数が 128 でない場合は例外になります。 |
| `clear_tuning(channel)` | `set_tuning` で設定したチューニングを解除します。 |

### レンダリング・ゲイン

| メソッド | 説明 |
|---|---|
| `write(n_frames) -> bytes` | `n_frames` フレームのステレオ PCM を生成し、float32 リトルエンディアンのインターリーブ済みバイト列（L R L R ...）で返します。GIL を解放して実行されるため、バックグラウンドスレッドでの長時間レンダリングでも UI スレッドをブロックしません。 |
| `set_gain(gain)` | 全体ゲインを変更します。 |
| `gain() -> float` | 現在の全体ゲインを返します。 |
| `set_polyphony(polyphony)` | 同時発音数の上限を変更します（1〜65535）。 |
| `polyphony() -> int` | 現在の同時発音数の上限を返します。 |

### エラー

ほとんどのメソッドは、失敗時に `RuntimeError` を送出します。`load_soundfont()` 前に `program_select()` を呼ぶと、`RuntimeError` になります。

## 関連

- oxisynth: <https://crates.io/crates/oxisynth>
- PyO3: <https://pyo3.rs/>
- maturin: <https://www.maturin.rs/>
