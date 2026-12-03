// SPDX-License-Identifier: GPL-3.0-or-later
//! XAudio2 (`xaudio2_9.dll`), mixed by the host and played through
//! PulseAudio/PipeWire.
//!
//! - **Objects:** the engine is COM (`IXAudio2`); voices and callbacks are
//!   plain vtables, as in XAudio2. Structures are byte-packed.
//! - **Mixing:** a guest thread (it calls back into the title) mixes every
//!   started source voice into the mastering voice's format, in 10 ms
//!   passes: sample conversion (8/16/32-bit PCM, 32-bit float), linear
//!   resampling (source rate times the frequency ratio), mono/stereo
//!   channel mapping and volume. Submix voices and send routing are
//!   ignored; everything reaches the master. Voice callbacks (pass start and
//!   end, buffer start and end, loop end, stream end) and engine callbacks
//!   run on that thread, like XAudio2's own.
//! - **Output:** float stereo through `libpulse-simple` (loaded at run
//!   time; PipeWire provides it). Its blocking writes pace the mixer. With
//!   no audio server, or `HEMATITE_AUDIO=off`, the mixer still runs on a
//!   10 ms timer so titles behave the same, silently.

#![allow(clippy::missing_safety_doc)]

use std::collections::VecDeque;
use std::ffi::{c_char, c_void, CString};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use crate::com::{guid, read_guid, Guid};
use crate::ExportAddr;

pub fn resolve(name: &str) -> Option<ExportAddr> {
    match name {
        "XAudio2Create" => Some(xaudio2_create as *const () as usize),
        _ => None,
    }
}

pub fn resolve_ordinal(ordinal: u16) -> Option<ExportAddr> {
    match ordinal {
        1 => Some(xaudio2_create as *const () as usize),
        _ => None,
    }
}

const S_OK: i32 = 0;
const E_NOINTERFACE: i32 = 0x8000_4002u32 as i32;
const E_POINTER: i32 = 0x8000_4003u32 as i32;
const E_INVALIDARG: i32 = 0x8007_0057u32 as i32;
const XAUDIO2_E_INVALID_CALL: i32 = 0x8896_0001u32 as i32;

const IID_IUNKNOWN: Guid = guid(0, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
const IID_IXAUDIO2: Guid = guid(
    0x2b02e3cf,
    0x2e0b,
    0x4ec3,
    [0xbe, 0x45, 0x1b, 0x2a, 0x3f, 0xe7, 0x21, 0x0d],
);

const END_OF_STREAM: u32 = 0x40;
const LOOP_INFINITE: u32 = 255;
const NO_SAMPLES_PLAYED: u32 = 0x100;

/// Output format: float stereo at the mastering voice's rate.
const OUT_CHANNELS: usize = 2;
const DEFAULT_RATE: u32 = 48_000;
/// One mixing pass.
const PASS: Duration = Duration::from_millis(10);

// ------------------------------------------------------------------ guest structures (packed)

/// `WAVEFORMATEX` (and the start of `WAVEFORMATEXTENSIBLE`).
#[repr(C, packed(1))]
#[derive(Clone, Copy)]
struct WaveFormat {
    tag: u16,
    channels: u16,
    rate: u32,
    avg_bytes: u32,
    block_align: u16,
    bits: u16,
    extra: u16,
}

#[repr(C, packed(1))]
#[derive(Clone, Copy)]
struct XBuffer {
    flags: u32,
    audio_bytes: u32,
    data: u64,
    play_begin: u32,
    play_length: u32,
    loop_begin: u32,
    loop_length: u32,
    loop_count: u32,
    context: u64,
}

const _: () = assert!(std::mem::size_of::<XBuffer>() == 44);

#[repr(C, packed(1))]
struct VoiceState {
    current_context: u64,
    buffers_queued: u32,
    samples_played: u64,
}

#[repr(C, packed(1))]
struct VoiceDetails {
    creation_flags: u32,
    active_flags: u32,
    input_channels: u32,
    input_rate: u32,
}

// ------------------------------------------------------------------ the mixing core (pure)

#[derive(Debug, Clone, Copy, PartialEq)]
enum SampleKind {
    U8,
    I16,
    I32,
    F32,
}

#[derive(Debug, Clone, Copy)]
struct Format {
    channels: usize,
    rate: u32,
    kind: SampleKind,
}

impl Format {
    fn frame_bytes(&self) -> usize {
        self.channels
            * match self.kind {
                SampleKind::U8 => 1,
                SampleKind::I16 => 2,
                SampleKind::I32 | SampleKind::F32 => 4,
            }
    }

    unsafe fn parse(p: *const WaveFormat) -> Option<Format> {
        let f = p.read_unaligned();
        let mut tag = f.tag;
        if tag == 0xFFFE && f.extra >= 22 {
            // WAVEFORMATEXTENSIBLE: the SubFormat GUID's first field is the tag.
            tag = ((p as *const u8).add(24) as *const u16).read_unaligned();
        }
        let kind = match (tag, f.bits) {
            (1, 8) => SampleKind::U8,
            (1, 16) => SampleKind::I16,
            (1, 32) => SampleKind::I32,
            (3, 32) => SampleKind::F32,
            _ => return None,
        };
        if f.channels == 0 || f.rate == 0 {
            return None;
        }
        Some(Format {
            channels: f.channels as usize,
            rate: f.rate,
            kind,
        })
    }
}

/// A queued buffer, in frames.
#[derive(Debug, Clone)]
struct Buffer {
    data: u64,
    /// The play region: [begin, end).
    begin: u32,
    end: u32,
    loop_begin: u32,
    loop_end: u32,
    loops_left: u32,
    context: u64,
    end_of_stream: bool,
    started: bool,
}

/// Something a voice tells its callback after a pass.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Event {
    BufferStart(u64),
    BufferEnd(u64),
    LoopEnd(u64),
    StreamEnd,
}

struct Source {
    format: Format,
    callback: u64,
    buffers: VecDeque<Buffer>,
    playing: bool,
    volume: f32,
    freq_ratio: f32,
    /// Position in the current buffer, in source frames.
    pos: f64,
    samples_played: u64,
    /// Source frames consumed, fractional (SamplesPlayed counts source
    /// samples, not output frames).
    played: f64,
    /// The last buffer had END_OF_STREAM: an empty queue is expected, not
    /// starvation (for the trace). Cleared when new audio is submitted.
    ended: bool,
    /// Events for buffers flushed between passes.
    pending: Vec<Event>,
}

/// Read one sample (channel `ch` of frame `frame`) as a float.
unsafe fn sample(data: u64, format: &Format, frame: u32, ch: usize) -> f32 {
    let p = data as usize + frame as usize * format.frame_bytes();
    match format.kind {
        SampleKind::U8 => (*(p as *const u8).add(ch) as f32 - 128.0) / 128.0,
        SampleKind::I16 => (p as *const i16).add(ch).read_unaligned() as f32 / 32768.0,
        SampleKind::I32 => (p as *const i32).add(ch).read_unaligned() as f32 / 2_147_483_648.0,
        SampleKind::F32 => (p as *const f32).add(ch).read_unaligned(),
    }
}

/// Mix `frames` output frames of `src` (at `out_rate`) into `out`
/// (interleaved stereo), returning what its callback should hear.
unsafe fn mix_source(src: &mut Source, out: &mut [f32], frames: usize, out_rate: u32, gain: f32) -> Vec<Event> {
    let mut events = std::mem::take(&mut src.pending);
    let step = src.format.rate as f64 * src.freq_ratio.max(0.0005) as f64 / out_rate as f64;
    let vol = src.volume * gain;
    let ch = src.format.channels;
    let mut i = 0;
    while i < frames {
        let Some(buf) = src.buffers.front_mut() else {
            if !src.ended {
                STARVED.fetch_add((frames - i) as u64, Ordering::Relaxed);
            }
            break;
        };
        if !buf.started {
            buf.started = true;
            src.pos = buf.begin as f64;
            events.push(Event::BufferStart(buf.context));
        }
        let limit = if buf.loops_left > 0 { buf.loop_end } else { buf.end };
        if src.pos >= limit as f64 {
            if buf.loops_left > 0 {
                if buf.loops_left != LOOP_INFINITE {
                    buf.loops_left -= 1;
                }
                src.pos -= (buf.loop_end - buf.loop_begin) as f64;
                events.push(Event::LoopEnd(buf.context));
                continue;
            }
            let done = src.buffers.pop_front().expect("current buffer");
            events.push(Event::BufferEnd(done.context));
            src.ended = done.end_of_stream;
            src.ended = done.end_of_stream;
            if done.end_of_stream {
                events.push(Event::StreamEnd);
            }
            // Carry the fractional position into the next buffer.
            let over = src.pos - limit as f64;
            if let Some(next) = src.buffers.front_mut() {
                next.started = true;
                events.push(Event::BufferStart(next.context));
                src.pos = next.begin as f64 + over;
            }
            continue;
        }
        let f0 = src.pos.floor() as u32;
        let f1 = (f0 + 1).min(limit.saturating_sub(1).max(f0));
        let t = (src.pos - f0 as f64) as f32;
        let read = |c: usize| {
            let a = sample(buf.data, &src.format, f0, c);
            let b = sample(buf.data, &src.format, f1, c);
            a + (b - a) * t
        };
        let (l, r) = if ch == 1 {
            let m = read(0);
            (m, m)
        } else {
            (read(0), read(1))
        };
        out[i * OUT_CHANNELS] += l * vol;
        out[i * OUT_CHANNELS + 1] += r * vol;
        src.pos += step;
        src.played += step;
        src.samples_played = src.played as u64;
        i += 1;
    }
    // A buffer whose last sample played this pass ends in this pass.
    let pos = src.pos;
    if let Some(done) = src
        .buffers
        .pop_front_if(|b| b.started && b.loops_left == 0 && pos >= b.end as f64)
    {
        events.push(Event::BufferEnd(done.context));
        if done.end_of_stream {
            events.push(Event::StreamEnd);
        }
        if let Some(next) = src.buffers.front() {
            src.pos = next.begin as f64 + (pos - done.end as f64);
        }
    }
    events
}

// ------------------------------------------------------------------ voices

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Source,
    Submix,
    Master,
}

/// A voice as the guest sees it: a vtable pointer first.
#[repr(C)]
struct Voice {
    vtbl: *const usize,
    kind: Kind,
    channels: u32,
    rate: u32,
    volume: Mutex<f32>,
    source: Mutex<Option<Source>>,
}

struct Engine {
    running: bool,
    master: Option<u64>,
    sources: Vec<u64>,
    callbacks: Vec<u64>,
    mixer_started: bool,
}

static ENGINE: Mutex<Engine> = Mutex::new(Engine {
    running: false,
    master: None,
    sources: Vec::new(),
    callbacks: Vec::new(),
    mixer_started: false,
});

fn engine() -> std::sync::MutexGuard<'static, Engine> {
    ENGINE.lock().unwrap_or_else(|e| e.into_inner())
}

unsafe fn voice<'a>(p: u64) -> &'a Voice {
    &*(p as *const Voice)
}

fn voice_vtable(kind: Kind) -> *const usize {
    static SOURCE: OnceLock<Vec<usize>> = OnceLock::new();
    static SUBMIX: OnceLock<Vec<usize>> = OnceLock::new();
    static MASTER: OnceLock<Vec<usize>> = OnceLock::new();
    let common = || -> Vec<usize> {
        vec![
            v_get_voice_details as *const () as usize,
            v_ok1 as *const () as usize, // SetOutputVoices
            v_ok1 as *const () as usize, // SetEffectChain
            v_ok2 as *const () as usize, // EnableEffect
            v_ok2 as *const () as usize, // DisableEffect
            v_get_effect_state as *const () as usize,
            v_ok4 as *const () as usize,   // SetEffectParameters
            v_ok3 as *const () as usize,   // GetEffectParameters
            v_ok2 as *const () as usize,   // SetFilterParameters
            v_void1 as *const () as usize, // GetFilterParameters
            v_ok3 as *const () as usize,   // SetOutputFilterParameters
            v_void2 as *const () as usize, // GetOutputFilterParameters
            v_set_volume as *const () as usize,
            v_get_volume as *const () as usize,
            v_ok3 as *const () as usize, // SetChannelVolumes
            v_get_channel_volumes as *const () as usize,
            v_ok5 as *const () as usize, // SetOutputMatrix
            v_get_output_matrix as *const () as usize,
            v_destroy as *const () as usize,
        ]
    };
    let table = match kind {
        Kind::Source => SOURCE.get_or_init(|| {
            let mut v = common();
            v.extend_from_slice(&[
                s_start as *const () as usize,
                s_stop as *const () as usize,
                s_submit as *const () as usize,
                s_flush as *const () as usize,
                v_ok0 as *const () as usize, // Discontinuity
                s_exit_loop as *const () as usize,
                s_get_state as *const () as usize,
                s_set_frequency_ratio as *const () as usize,
                s_get_frequency_ratio as *const () as usize,
                v_ok1 as *const () as usize, // SetSourceSampleRate
            ]);
            v
        }),
        Kind::Submix => SUBMIX.get_or_init(common),
        Kind::Master => MASTER.get_or_init(|| {
            let mut v = common();
            v.push(m_get_channel_mask as *const () as usize);
            v
        }),
    };
    table.as_ptr()
}

fn new_voice(kind: Kind, channels: u32, rate: u32, source: Option<Source>) -> u64 {
    Box::into_raw(Box::new(Voice {
        vtbl: voice_vtable(kind),
        kind,
        channels,
        rate,
        volume: Mutex::new(1.0),
        source: Mutex::new(source),
    })) as u64
}

unsafe extern "win64" fn v_get_voice_details(this: u64, out: *mut VoiceDetails) {
    let v = voice(this);
    if !out.is_null() {
        out.write(VoiceDetails {
            creation_flags: 0,
            active_flags: 0,
            input_channels: v.channels,
            input_rate: v.rate,
        });
    }
}

extern "win64" fn v_ok0(_this: u64) -> i32 {
    S_OK
}
extern "win64" fn v_ok1(_this: u64, _a: u64) -> i32 {
    S_OK
}
extern "win64" fn v_ok2(_this: u64, _a: u64, _b: u64) -> i32 {
    S_OK
}
extern "win64" fn v_ok3(_this: u64, _a: u64, _b: u64, _c: u64) -> i32 {
    S_OK
}
extern "win64" fn v_ok4(_this: u64, _a: u64, _b: u64, _c: u64, _d: u64) -> i32 {
    S_OK
}
extern "win64" fn v_ok5(_this: u64, _a: u64, _b: u64, _c: u64, _d: u64, _e: u64) -> i32 {
    S_OK
}
extern "win64" fn v_void1(_this: u64, _a: u64) {}
extern "win64" fn v_void2(_this: u64, _a: u64, _b: u64) {}

unsafe extern "win64" fn v_get_effect_state(_this: u64, _index: u32, enabled: *mut i32) {
    if !enabled.is_null() {
        *enabled = 0;
    }
}

unsafe extern "win64" fn v_set_volume(this: u64, volume: f32, _op: u32) -> i32 {
    *voice(this).volume.lock().unwrap_or_else(|e| e.into_inner()) = volume;
    // Source voices: the mixer applies the source's own volume.
    with_source(this, |s| s.volume = volume);
    S_OK
}

unsafe extern "win64" fn v_get_volume(this: u64, out: *mut f32) {
    if !out.is_null() {
        *out = *voice(this).volume.lock().unwrap_or_else(|e| e.into_inner());
    }
}

unsafe extern "win64" fn v_get_channel_volumes(_this: u64, channels: u32, out: *mut f32) {
    if !out.is_null() {
        for i in 0..channels as usize {
            *out.add(i) = 1.0;
        }
    }
}

/// An identity-like matrix (channel i to output i).
unsafe extern "win64" fn v_get_output_matrix(_this: u64, _dest: u64, src: u32, dst: u32, out: *mut f32) {
    if !out.is_null() {
        for d in 0..dst as usize {
            for s in 0..src as usize {
                *out.add(d * src as usize + s) = if d == s || src == 1 { 1.0 } else { 0.0 };
            }
        }
    }
}

/// Held by the mixer for a whole pass. DestroyVoice takes it before freeing,
/// so a voice is never freed while a pass is using it.
static PASS_LOCK: Mutex<()> = Mutex::new(());
thread_local! {
    /// On the mixer thread inside a pass (callbacks run there).
    static IN_PASS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Voices destroyed from a callback, freed when the pass ends.
    static DEFERRED: std::cell::RefCell<Vec<u64>> = const { std::cell::RefCell::new(Vec::new()) };
}

unsafe extern "win64" fn v_destroy(this: u64) {
    {
        let mut e = engine();
        e.sources.retain(|&s| s != this);
        if e.master == Some(this) {
            e.master = None;
        }
    }
    if IN_PASS.with(|p| p.get()) {
        // From a voice callback: the pass may still use it.
        DEFERRED.with(|d| d.borrow_mut().push(this));
        return;
    }
    let _pass = PASS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    drop(Box::from_raw(this as *mut Voice));
}

unsafe fn with_source<R>(this: u64, f: impl FnOnce(&mut Source) -> R) -> Option<R> {
    voice(this)
        .source
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_mut()
        .map(f)
}

unsafe extern "win64" fn s_start(this: u64, _flags: u32, _op: u32) -> i32 {
    with_source(this, |s| s.playing = true);
    S_OK
}

unsafe extern "win64" fn s_stop(this: u64, _flags: u32, _op: u32) -> i32 {
    with_source(this, |s| s.playing = false);
    S_OK
}

unsafe extern "win64" fn s_submit(this: u64, buffer: *const XBuffer, _wma: u64) -> i32 {
    if buffer.is_null() {
        return E_POINTER;
    }
    let b = buffer.read_unaligned();
    let r = with_source(this, |s| {
        let frame = s.format.frame_bytes() as u32;
        let total = b.audio_bytes / frame.max(1);
        let begin = b.play_begin.min(total);
        let end = if b.play_length == 0 {
            total
        } else {
            (begin + b.play_length).min(total)
        };
        let (loop_begin, loop_end) = if b.loop_count == 0 {
            (begin, end)
        } else {
            let lb = b.loop_begin.clamp(begin, end);
            let le = if b.loop_length == 0 {
                end
            } else {
                (lb + b.loop_length).min(end)
            };
            (lb, le)
        };
        if b.data == 0 || end <= begin {
            return XAUDIO2_E_INVALID_CALL;
        }
        SUBMITTED.fetch_add((end - begin) as u64, Ordering::Relaxed);
        SUBMITS.fetch_add(1, Ordering::Relaxed);
        s.ended = false;
        s.buffers.push_back(Buffer {
            data: b.data,
            begin,
            end,
            loop_begin,
            loop_end,
            loops_left: if loop_end > loop_begin { b.loop_count } else { 0 },
            context: b.context,
            end_of_stream: b.flags & END_OF_STREAM != 0,
            started: false,
        });
        S_OK
    });
    r.unwrap_or(XAUDIO2_E_INVALID_CALL)
}

/// Drop the buffers that haven't started; their `OnBufferEnd` comes with
/// the next pass.
unsafe extern "win64" fn s_flush(this: u64) -> i32 {
    with_source(this, |s| {
        let keep = usize::from(s.playing && s.buffers.front().is_some_and(|b| b.started));
        let removed: Vec<Buffer> = s.buffers.drain(keep..).collect();
        s.pending.extend(removed.iter().map(|b| Event::BufferEnd(b.context)));
    });
    S_OK
}

unsafe extern "win64" fn s_exit_loop(this: u64, _op: u32) -> i32 {
    with_source(this, |s| {
        if let Some(b) = s.buffers.front_mut() {
            b.loops_left = 0;
        }
    });
    S_OK
}

unsafe extern "win64" fn s_get_state(this: u64, out: *mut VoiceState, flags: u32) {
    if out.is_null() {
        return;
    }
    let state = with_source(this, |s| VoiceState {
        current_context: s.buffers.front().map_or(0, |b| b.context),
        buffers_queued: s.buffers.len() as u32,
        samples_played: if flags & NO_SAMPLES_PLAYED != 0 {
            0
        } else {
            s.samples_played
        },
    });
    if let Some(st) = state {
        out.write(st);
    }
}

unsafe extern "win64" fn s_set_frequency_ratio(this: u64, ratio: f32, _op: u32) -> i32 {
    with_source(this, |s| s.freq_ratio = ratio);
    S_OK
}

unsafe extern "win64" fn s_get_frequency_ratio(this: u64, out: *mut f32) {
    if let (false, Some(r)) = (out.is_null(), with_source(this, |s| s.freq_ratio)) {
        *out = r;
    }
}

/// `SPEAKER_FRONT_LEFT | SPEAKER_FRONT_RIGHT`.
unsafe extern "win64" fn m_get_channel_mask(_this: u64, out: *mut u32) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    *out = 3;
    S_OK
}

// ------------------------------------------------------------------ the engine (COM)

#[repr(C)]
struct EngineObject {
    vtbl: *const usize,
    refs: AtomicU32,
}

fn engine_vtable() -> *const usize {
    static VTBL: OnceLock<Vec<usize>> = OnceLock::new();
    VTBL.get_or_init(|| {
        vec![
            e_query_interface as *const () as usize,
            e_add_ref as *const () as usize,
            e_release as *const () as usize,
            e_register_for_callbacks as *const () as usize,
            e_unregister_for_callbacks as *const () as usize,
            e_create_source_voice as *const () as usize,
            e_create_submix_voice as *const () as usize,
            e_create_mastering_voice as *const () as usize,
            e_start_engine as *const () as usize,
            e_stop_engine as *const () as usize,
            v_ok1 as *const () as usize, // CommitChanges
            e_get_performance_data as *const () as usize,
            v_void2 as *const () as usize, // SetDebugConfiguration
        ]
    })
    .as_ptr()
}

unsafe extern "win64" fn e_query_interface(this: *mut EngineObject, iid: *const u8, out: *mut u64) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    let g = read_guid(iid);
    if g == IID_IUNKNOWN || g == IID_IXAUDIO2 {
        e_add_ref(this);
        *out = this as u64;
        S_OK
    } else {
        *out = 0;
        E_NOINTERFACE
    }
}

unsafe extern "win64" fn e_add_ref(this: *mut EngineObject) -> u32 {
    (*this).refs.fetch_add(1, Ordering::AcqRel) + 1
}

/// The engine object itself lives on (the mixer may still be using its
/// state); releasing the last reference stops the engine.
unsafe extern "win64" fn e_release(this: *mut EngineObject) -> u32 {
    let n = (*this).refs.fetch_sub(1, Ordering::AcqRel).saturating_sub(1);
    if n == 0 {
        engine().running = false;
    }
    n
}

unsafe extern "win64" fn e_register_for_callbacks(_this: u64, callback: u64) -> i32 {
    if callback == 0 {
        return E_INVALIDARG;
    }
    engine().callbacks.push(callback);
    S_OK
}

unsafe extern "win64" fn e_unregister_for_callbacks(_this: u64, callback: u64) {
    engine().callbacks.retain(|&c| c != callback);
}

/// `CreateSourceVoice(&voice, format, flags, maxFrequencyRatio, callback,
/// sends, effects)`.
unsafe extern "win64" fn e_create_source_voice(
    _this: u64,
    out: *mut u64,
    format: *const WaveFormat,
    _flags: u32,
    _max_ratio: f32,
    callback: u64,
    _sends: u64,
    _effects: u64,
) -> i32 {
    if out.is_null() || format.is_null() {
        return E_POINTER;
    }
    let Some(fmt) = Format::parse(format) else {
        crate::com::note_once(format!(
            "XAudio2: unsupported source format (tag {:#x}, {} bits)",
            { format.read_unaligned().tag },
            { format.read_unaligned().bits }
        ));
        return E_INVALIDARG;
    };
    let v = new_voice(
        Kind::Source,
        fmt.channels as u32,
        fmt.rate,
        Some(Source {
            format: fmt,
            callback,
            buffers: VecDeque::new(),
            playing: false,
            volume: 1.0,
            freq_ratio: 1.0,
            pos: 0.0,
            samples_played: 0,
            played: 0.0,
            ended: false,
            pending: Vec::new(),
        }),
    );
    engine().sources.push(v);
    *out = v;
    S_OK
}

unsafe extern "win64" fn e_create_submix_voice(
    _this: u64,
    out: *mut u64,
    channels: u32,
    rate: u32,
    _flags: u32,
    _stage: u32,
    _sends: u64,
    _effects: u64,
) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    *out = new_voice(Kind::Submix, channels, rate, None);
    S_OK
}

/// `CreateMasteringVoice(&voice, channels, rate, flags, deviceId, effects,
/// category)`: stereo at the requested rate (48 kHz by default).
unsafe extern "win64" fn e_create_mastering_voice(
    _this: u64,
    out: *mut u64,
    _channels: u32,
    rate: u32,
    _flags: u32,
    _device: u64,
    _effects: u64,
    _category: u32,
) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    let rate = if rate == 0 { DEFAULT_RATE } else { rate };
    let v = new_voice(Kind::Master, OUT_CHANNELS as u32, rate, None);
    let start_mixer = {
        let mut e = engine();
        e.master = Some(v);
        e.running = true;
        !std::mem::replace(&mut e.mixer_started, true)
    };
    if start_mixer {
        let r = hematite_loader::spawn_guest_thread(
            mixer_main as *const () as usize,
            0,
            256 * 1024,
            Box::new(|| {}),
            Box::new(|_| {}),
        );
        if let Err(err) = r {
            eprintln!("hematite: XAudio2 mixer thread: {err}");
        }
    }
    *out = v;
    S_OK
}

unsafe extern "win64" fn e_start_engine(_this: u64) -> i32 {
    engine().running = true;
    S_OK
}

unsafe extern "win64" fn e_stop_engine(_this: u64) {
    engine().running = false;
}

/// `XAUDIO2_PERFORMANCE_DATA` (64 bytes): nothing to report.
unsafe extern "win64" fn e_get_performance_data(_this: u64, out: *mut u8) {
    if !out.is_null() {
        std::ptr::write_bytes(out, 0, 64);
    }
}

/// `XAudio2Create(&xaudio2, flags, processor)`.
unsafe extern "win64" fn xaudio2_create(out: *mut u64, _flags: u32, _processor: u32) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    *out = Box::into_raw(Box::new(EngineObject {
        vtbl: engine_vtable(),
        refs: AtomicU32::new(1),
    })) as u64;
    S_OK
}

// ------------------------------------------------------------------ the mixer thread

unsafe fn call(callback: u64, slot: usize) -> usize {
    *(*(callback as *const *const usize)).add(slot)
}

/// One pass: mix every playing source, call the callbacks, return the
/// samples (interleaved stereo).
unsafe fn mix_pass(out_rate: u32, frames: usize) -> Vec<f32> {
    let pass = PASS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    IN_PASS.with(|p| p.set(true));
    let out = mix_pass_locked(out_rate, frames);
    IN_PASS.with(|p| p.set(false));
    drop(pass);
    for v in DEFERRED.with(|d| std::mem::take(&mut *d.borrow_mut())) {
        drop(Box::from_raw(v as *mut Voice));
    }
    out
}

unsafe fn mix_pass_locked(out_rate: u32, frames: usize) -> Vec<f32> {
    let (sources, callbacks, master) = {
        let e = engine();
        (e.sources.clone(), e.callbacks.clone(), e.master)
    };
    for &c in &callbacks {
        let f: unsafe extern "win64" fn(u64) = std::mem::transmute(call(c, 0));
        f(c);
    }
    let gain = master.map_or(1.0, |m| *voice(m).volume.lock().unwrap_or_else(|e| e.into_inner()));
    let mut out = vec![0f32; frames * OUT_CHANNELS];
    for v in sources {
        // Pass start: how many bytes the voice will want this pass.
        let (callback, playing, needed) = match with_source(v, |s| {
            let needed = (frames as f64 * s.format.rate as f64 * s.freq_ratio as f64 / out_rate as f64).ceil() as u32
                * s.format.frame_bytes() as u32;
            (s.callback, s.playing, needed)
        }) {
            Some(x) => x,
            None => continue,
        };
        if callback != 0 && playing {
            let f: unsafe extern "win64" fn(u64, u32) = std::mem::transmute(call(callback, 0));
            f(callback, needed);
        }
        let events = with_source(v, |s| {
            if s.playing {
                mix_source(s, &mut out, frames, out_rate, gain)
            } else {
                std::mem::take(&mut s.pending)
            }
        })
        .unwrap_or_default();
        // Counted for the trace whether or not the voice has a callback.
        let ends = events.iter().filter(|e| matches!(e, Event::BufferEnd(_))).count();
        ENDS.fetch_add(ends as u64, Ordering::Relaxed);
        if callback == 0 {
            continue;
        }
        for ev in events {
            match ev {
                Event::BufferStart(ctx) => {
                    let f: unsafe extern "win64" fn(u64, u64) = std::mem::transmute(call(callback, 3));
                    f(callback, ctx);
                }
                Event::BufferEnd(ctx) => {
                    let f: unsafe extern "win64" fn(u64, u64) = std::mem::transmute(call(callback, 4));
                    f(callback, ctx);
                }
                Event::LoopEnd(ctx) => {
                    let f: unsafe extern "win64" fn(u64, u64) = std::mem::transmute(call(callback, 5));
                    f(callback, ctx);
                }
                Event::StreamEnd => {
                    let f: unsafe extern "win64" fn(u64) = std::mem::transmute(call(callback, 2));
                    f(callback);
                }
            }
        }
        if playing {
            let f: unsafe extern "win64" fn(u64) = std::mem::transmute(call(callback, 1));
            f(callback);
        }
    }
    for &c in &callbacks {
        let f: unsafe extern "win64" fn(u64) = std::mem::transmute(call(c, 1));
        f(c);
    }
    out
}

/// The host audio stream (`libpulse-simple`).
struct Output {
    stream: usize,
    write: unsafe extern "C" fn(usize, *const c_void, usize, *mut i32) -> i32,
}

#[repr(C)]
struct SampleSpec {
    format: i32,
    rate: u32,
    channels: u8,
}

#[repr(C)]
struct BufferAttr {
    maxlength: u32,
    tlength: u32,
    prebuf: u32,
    minreq: u32,
    fragsize: u32,
}

fn open_output(rate: u32) -> Option<Output> {
    if std::env::var("HEMATITE_AUDIO").is_ok_and(|v| v == "off") {
        return None;
    }
    extern "C" {
        fn dlopen(name: *const c_char, flags: i32) -> *mut c_void;
        fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    }
    unsafe {
        let lib = dlopen(c"libpulse-simple.so.0".as_ptr(), 2);
        if lib.is_null() {
            eprintln!("hematite: no libpulse-simple.so.0; audio is silent");
            return None;
        }
        let new = dlsym(lib, c"pa_simple_new".as_ptr());
        let write = dlsym(lib, c"pa_simple_write".as_ptr());
        if new.is_null() || write.is_null() {
            return None;
        }
        type New = unsafe extern "C" fn(
            *const c_char,
            *const c_char,
            i32,
            *const c_char,
            *const c_char,
            *const SampleSpec,
            *const c_void,
            *const BufferAttr,
            *mut i32,
        ) -> usize;
        let new: New = std::mem::transmute(new);
        let spec = SampleSpec {
            format: 5, // PA_SAMPLE_FLOAT32LE
            rate,
            channels: OUT_CHANNELS as u8,
        };
        // About 40 ms of buffering: low latency, few underruns.
        let bytes_per_ms = rate / 1000 * (OUT_CHANNELS as u32) * 4;
        let attr = BufferAttr {
            maxlength: u32::MAX,
            tlength: bytes_per_ms * 40,
            prebuf: u32::MAX,
            minreq: u32::MAX,
            fragsize: u32::MAX,
        };
        let name = CString::new(format!("Hematite: {}", crate::storage::display_name())).unwrap_or_default();
        let mut err = 0;
        let stream = new(
            std::ptr::null(),
            name.as_ptr(),
            1, // PA_STREAM_PLAYBACK
            std::ptr::null(),
            c"XAudio2".as_ptr(),
            &spec,
            std::ptr::null(),
            &attr,
            &mut err,
        );
        if stream == 0 {
            eprintln!("hematite: couldn't open an audio stream (PulseAudio error {err}); audio is silent");
            return None;
        }
        Some(Output {
            stream,
            write: std::mem::transmute::<*mut c_void, unsafe extern "C" fn(usize, *const c_void, usize, *mut i32) -> i32>(
                write,
            ),
        })
    }
}

static MIXER_RUNNING: AtomicBool = AtomicBool::new(false);

/// `HEMATITE_AUDIO_TRACE=1`: once a second, how much of the output had no
/// queued audio (a title that can't keep up, or is stalled elsewhere),
/// the queue lengths, and what was submitted and finished.
fn audio_trace() {
    static ON: OnceLock<bool> = OnceLock::new();
    static PASSES: AtomicU64 = AtomicU64::new(0);
    if !*ON.get_or_init(|| std::env::var_os("HEMATITE_AUDIO_TRACE").is_some()) {
        return;
    }
    if !(PASSES.fetch_add(1, Ordering::Relaxed) + 1).is_multiple_of(100) {
        return;
    }
    let queued: Vec<usize> = engine()
        .sources
        .iter()
        .filter_map(|&v| unsafe { with_source(v, |s| s.buffers.len()) })
        .collect();
    eprintln!(
        "hematite: audio: {} frames starved in the last second; queued {:?}; {} frames submitted in {} buffers; {} buffer ends",
        STARVED.swap(0, Ordering::Relaxed),
        queued,
        SUBMITTED.swap(0, Ordering::Relaxed),
        SUBMITS.swap(0, Ordering::Relaxed),
        ENDS.swap(0, Ordering::Relaxed)
    );
}
static STARVED: AtomicU64 = AtomicU64::new(0);
static SUBMITTED: AtomicU64 = AtomicU64::new(0);
static SUBMITS: AtomicU64 = AtomicU64::new(0);
static ENDS: AtomicU64 = AtomicU64::new(0);

/// The mixer thread (a guest thread: callbacks run guest code).
unsafe extern "win64" fn mixer_main(_param: u64) -> u32 {
    MIXER_RUNNING.store(true, Ordering::Release);
    let rate = engine().master.map_or(DEFAULT_RATE, |m| voice(m).rate);
    let output = open_output(rate);
    let frames = (rate as u64 * PASS.as_millis() as u64 / 1000) as usize;
    let mut next = std::time::Instant::now();
    loop {
        if !engine().running {
            std::thread::sleep(PASS);
            next = std::time::Instant::now();
            continue;
        }
        let samples = mix_pass(rate, frames);
        audio_trace();
        match &output {
            Some(o) => {
                let mut err = 0;
                // Blocks while the server's buffer is full: this paces us.
                (o.write)(o.stream, samples.as_ptr() as *const c_void, samples.len() * 4, &mut err);
            }
            None => {
                next += PASS;
                if let Some(wait) = next.checked_duration_since(std::time::Instant::now()) {
                    std::thread::sleep(wait);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(rate: u32, channels: usize, kind: SampleKind) -> Source {
        Source {
            format: Format { channels, rate, kind },
            callback: 0,
            buffers: VecDeque::new(),
            playing: true,
            volume: 1.0,
            freq_ratio: 1.0,
            pos: 0.0,
            samples_played: 0,
            played: 0.0,
            ended: false,
            pending: Vec::new(),
        }
    }

    fn buffer(data: &[i16], frames: u32, ctx: u64, eos: bool) -> Buffer {
        Buffer {
            data: data.as_ptr() as u64,
            begin: 0,
            end: frames,
            loop_begin: 0,
            loop_end: frames,
            loops_left: 0,
            context: ctx,
            end_of_stream: eos,
            started: false,
        }
    }

    #[test]
    fn mixes_and_reports_buffer_events() {
        // Two mono buffers of 4 frames at the output rate.
        let a = [16384i16; 4];
        let b = [-16384i16; 4];
        let mut s = source(48_000, 1, SampleKind::I16);
        s.buffers.push_back(buffer(&a, 4, 1, false));
        s.buffers.push_back(buffer(&b, 4, 2, true));
        let mut out = vec![0f32; 10 * 2];
        let ev = unsafe { mix_source(&mut s, &mut out, 10, 48_000, 1.0) };
        assert_eq!(
            ev,
            [
                Event::BufferStart(1),
                Event::BufferEnd(1),
                Event::BufferStart(2),
                Event::BufferEnd(2),
                Event::StreamEnd
            ]
        );
        assert_eq!((out[0], out[1]), (0.5, 0.5), "mono goes to both channels");
        assert_eq!(out[4 * 2], -0.5);
        assert_eq!(out[9 * 2], 0.0, "silence after the stream ends");
        assert_eq!(s.samples_played, 8);
    }

    #[test]
    fn resamples_and_loops() {
        // 24 kHz into 48 kHz: each source frame lasts two output frames.
        let data = [0i16, 32767, 0, 0, 0, 0, 0, 0];
        let mut s = source(24_000, 1, SampleKind::I16);
        let mut b = buffer(&data, 2, 7, false);
        b.loops_left = 1;
        s.buffers.push_back(b);
        let mut out = vec![0f32; 8 * 2];
        let ev = unsafe { mix_source(&mut s, &mut out, 8, 48_000, 1.0) };
        assert!((out[2] - 0.5).abs() < 0.01, "halfway between frames: {}", out[2]);
        assert_eq!(ev, [Event::BufferStart(7), Event::LoopEnd(7), Event::BufferEnd(7)]);
    }

    #[test]
    fn formats_parse() {
        let pcm = WaveFormat {
            tag: 1,
            channels: 2,
            rate: 44_100,
            avg_bytes: 0,
            block_align: 4,
            bits: 16,
            extra: 0,
        };
        let f = unsafe { Format::parse(&pcm) }.unwrap();
        assert_eq!(
            (f.channels, f.rate, f.kind, f.frame_bytes()),
            (2, 44_100, SampleKind::I16, 4)
        );
        let float = WaveFormat {
            tag: 3,
            bits: 32,
            ..pcm
        };
        assert_eq!(unsafe { Format::parse(&float) }.unwrap().kind, SampleKind::F32);
        let bad = WaveFormat { tag: 2, ..pcm }; // ADPCM
        assert!(unsafe { Format::parse(&bad) }.is_none());
    }
}
