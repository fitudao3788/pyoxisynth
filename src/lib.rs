use std::fs::File;
use std::io::BufReader;

use pyo3::exceptions::PyRuntimeError;
use pyo3::prelude::*;
use pyo3::types::PyBytes;

fn err_to_py<E: std::fmt::Debug>(e: E) -> PyErr {
    PyRuntimeError::new_err(format!("{e:?}"))
}

/// A software MIDI synthesizer backed by oxisynth - the same engine
/// `tools/yao-player` uses for actual playback, and the one this project's
/// SoundFont-authoring workflow relies on for verification, since FluidSynth
/// has a confirmed bug where generator changes (gain, envelope release, ...)
/// on newly added/overwritten presets are silently not applied.
#[pyclass]
struct Synth {
    inner: oxisynth::Synth,
    sfont_id: Option<oxisynth::SoundFontId>,
}

#[pymethods]
impl Synth {
    #[new]
    #[pyo3(signature = (sample_rate=44100.0, gain=0.5, midi_channels=16, reverb_active=true, chorus_active=true, polyphony=256))]
    fn new(
        sample_rate: f32,
        gain: f32,
        midi_channels: u8,
        reverb_active: bool,
        chorus_active: bool,
        polyphony: u16,
    ) -> PyResult<Self> {
        let desc = oxisynth::SynthDescriptor {
            sample_rate,
            gain,
            midi_channels,
            reverb_active,
            chorus_active,
            polyphony,
            ..Default::default()
        };
        let inner = oxisynth::Synth::new(desc).map_err(err_to_py)?;
        Ok(Synth { inner, sfont_id: None })
    }

    /// Set the voice limit. When the pool is full, oxisynth steals the
    /// lowest-priority voice - freshly started voices rank lowest, so a
    /// saturated pool drops the newest notes of dense passages.
    fn set_polyphony(&mut self, polyphony: u16) -> PyResult<()> {
        self.inner.set_polyphony(polyphony).map_err(err_to_py)
    }

    /// Current voice limit.
    fn polyphony(&self) -> u32 {
        self.inner.polyphony()
    }

    /// Load an SF2 SoundFont from `path` and make it the active font on
    /// this synth (channel programs are reset to bank/preset 0 of it).
    /// Only one font is supported per instance - a second call replaces
    /// the id used by `program_select`, matching this project's one-file-
    /// per-render usage (see `karaokd_player/synth.py`).
    fn load_soundfont(&mut self, path: &str) -> PyResult<()> {
        let file = File::open(path).map_err(err_to_py)?;
        let mut reader = BufReader::new(file);
        let font = oxisynth::SoundFont::load(&mut reader).map_err(err_to_py)?;
        self.sfont_id = Some(self.inner.add_font(font, true));
        Ok(())
    }

    /// Directly select a channel's (bank, preset) on the loaded SoundFont,
    /// bypassing the 7-bit MIDI CC0 bank-select limit - `bank` may be e.g.
    /// 128 for the conventional GM percussion bank, same as FluidSynth's
    /// `fluid_synth_program_select`. Returns False (never raises) if no
    /// matching preset exists, so callers can implement a fallback chain
    /// the same way `fluid_synth_program_select`'s -1 return lets
    /// `karaokd_player/synth.py`'s `select_program` do today.
    fn program_select(&mut self, channel: u8, bank: u32, preset: u8) -> PyResult<bool> {
        let sfont_id = self.sfont_id.ok_or_else(|| {
            PyRuntimeError::new_err("no soundfont loaded - call load_soundfont() first")
        })?;
        Ok(self
            .inner
            .select_program(channel, sfont_id, bank, preset)
            .is_ok())
    }

    fn note_on(&mut self, channel: u8, key: u8, vel: u8) -> PyResult<()> {
        self.inner
            .send_event(oxisynth::MidiEvent::NoteOn { channel, key, vel })
            .map_err(err_to_py)
    }

    fn note_off(&mut self, channel: u8, key: u8) -> PyResult<()> {
        self.inner
            .send_event(oxisynth::MidiEvent::NoteOff { channel, key })
            .map_err(err_to_py)
    }

    fn control_change(&mut self, channel: u8, ctrl: u8, value: u8) -> PyResult<()> {
        self.inner
            .send_event(oxisynth::MidiEvent::ControlChange { channel, ctrl, value })
            .map_err(err_to_py)
    }

    fn program_change(&mut self, channel: u8, program_id: u8) -> PyResult<()> {
        self.inner
            .send_event(oxisynth::MidiEvent::ProgramChange { channel, program_id })
            .map_err(err_to_py)
    }

    fn pitch_bend(&mut self, channel: u8, value: u16) -> PyResult<()> {
        self.inner
            .send_event(oxisynth::MidiEvent::PitchBend { channel, value })
            .map_err(err_to_py)
    }

    fn channel_pressure(&mut self, channel: u8, value: u8) -> PyResult<()> {
        self.inner
            .send_event(oxisynth::MidiEvent::ChannelPressure { channel, value })
            .map_err(err_to_py)
    }

    fn poly_pressure(&mut self, channel: u8, key: u8, value: u8) -> PyResult<()> {
        self.inner
            .send_event(oxisynth::MidiEvent::PolyphonicKeyPressure { channel, key, value })
            .map_err(err_to_py)
    }

    fn all_notes_off(&mut self, channel: u8) -> PyResult<()> {
        self.inner
            .send_event(oxisynth::MidiEvent::AllNotesOff { channel })
            .map_err(err_to_py)
    }

    fn all_sound_off(&mut self, channel: u8) -> PyResult<()> {
        self.inner
            .send_event(oxisynth::MidiEvent::AllSoundOff { channel })
            .map_err(err_to_py)
    }

    fn system_reset(&mut self) -> PyResult<()> {
        self.inner
            .send_event(oxisynth::MidiEvent::SystemReset)
            .map_err(err_to_py)
    }

    /// Live-adjust one SF2 generator on a channel (additive on top of the
    /// preset's own value), the same knob `karaokd_player/synth.py`'s
    /// FluidSynth path drives via ctypes `fluid_synth_set_gen` to
    /// approximate XG part filter/envelope/LFO/fine-tune controls.
    /// `generator` is the raw SF2 2.01 generator id (section 8.1.3) -
    /// same numbering FluidSynth uses, so callers can share one constant
    /// table across both engines.
    fn set_gen(&mut self, channel: u8, generator: u8, value: f32) -> PyResult<()> {
        let ty = oxisynth::GeneratorType::const_try_from(generator)
            .ok_or_else(|| PyRuntimeError::new_err(format!("unknown generator id {generator}")))?;
        self.inner
            .set_gen(channel as usize, ty, value)
            .map_err(err_to_py)
    }

    /// Set the pitch wheel sensitivity (semitones) on a channel - the
    /// equivalent of RPN 0/1 / `fluid_synth_pitch_wheel_sens`, used for
    /// XG's per-part bend range.
    fn set_pitch_wheel_sensitivity(&mut self, channel: u8, semitones: u8) -> PyResult<()> {
        self.inner
            .set_pitch_wheel_sensitivity(channel, semitones)
            .map_err(err_to_py)
    }

    /// Apply a 128-entry per-key tuning (cents) to a channel, for XG's
    /// 12-note scale tuning - the equivalent of
    /// `fluid_synth_activate_octave_tuning`/`fluid_synth_activate_tuning`.
    /// `cents` must have exactly 128 entries (one per MIDI key 0-127).
    fn set_tuning(&mut self, channel: u8, cents: Vec<f64>) -> PyResult<()> {
        let pitch: [f64; 128] = cents
            .try_into()
            .map_err(|v: Vec<f64>| PyRuntimeError::new_err(format!("expected 128 entries, got {}", v.len())))?;
        self.inner
            .set_tuning(channel, Some(oxisynth::Tuning::new_key_tuning(pitch)))
            .map_err(err_to_py)
    }

    /// Remove any per-key tuning previously set with `set_tuning`.
    fn clear_tuning(&mut self, channel: u8) -> PyResult<()> {
        self.inner.set_tuning(channel, None).map_err(err_to_py)
    }

    /// Render `n_frames` stereo frames and return them as little-endian
    /// float32 interleaved bytes (LRLRLR...). On the Python side:
    /// `np.frombuffer(buf, dtype='<f4').reshape(-1, 2)`.
    ///
    /// `inner.write()` is released from the GIL via `Python::detach`: unlike
    /// pyfluidsynth (which calls into libfluidsynth through ctypes, and
    /// ctypes releases the GIL around every foreign-function call
    /// automatically), a PyO3 call stays in-process and keeps holding the
    /// GIL for its whole duration unless told otherwise. Without this, a
    /// whole-song render on a background thread (see
    /// karaokd_player/gui.py's `_stems_worker`) held the GIL continuously
    /// long enough that the Qt event loop on the main thread couldn't run
    /// at all, appearing as a full app freeze until the render finished.
    fn write<'py>(&mut self, py: Python<'py>, n_frames: usize) -> Bound<'py, PyBytes> {
        let mut buf = vec![0.0f32; n_frames * 2];
        let inner = &mut self.inner;
        py.detach(|| inner.write(buf.as_mut_slice()));
        let bytes: Vec<u8> = buf.iter().flat_map(|s| s.to_le_bytes()).collect();
        PyBytes::new(py, &bytes)
    }

    fn set_gain(&mut self, gain: f32) {
        self.inner.set_gain(gain);
    }

    fn gain(&self) -> f32 {
        self.inner.gain()
    }
}

/// pyoxisynth: Python bindings for oxisynth, a pure-Rust SoundFont2 MIDI
/// synthesizer. Built for this project because FluidSynth (both the CLI and
/// pyfluidsynth) has a confirmed bug where generator changes on newly
/// added/overwritten SF2 presets are not applied during synthesis - see
/// tools/oxisynth-sf2-check and the dam-hw-instrument-sampling skill for the
/// history. oxisynth is the engine tools/yao-player actually uses to play
/// DAM song data, so verifying through it (not FluidSynth) reflects real
/// playback behavior.
#[pymodule]
fn pyoxisynth(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<Synth>()?;
    Ok(())
}
