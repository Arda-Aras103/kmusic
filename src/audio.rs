use crate::models::EQ_FREQS;
use crossbeam_channel::Sender;
use reqwest::blocking::Client;
use std::ffi::{c_char, c_int, c_void, CString};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{DecoderOptions, CODEC_TYPE_OPUS};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::{FormatOptions, SeekMode, SeekTo};
use symphonia::core::io::{MediaSourceStream, MediaSourceStreamOptions, ReadOnlySource};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;
use symphonia::core::units::Time;

const SAMPLE_RATE: u32 = 48_000;
const CHANNELS: u8 = 2;
const BYTES_PER_FRAME: usize = 4 * CHANNELS as usize; // f32le stereo = 8 bytes
const CHUNK_FRAMES: usize = 512; // ~10.6ms per write for crisp pause/volume/EQ latency
const CHUNK_BYTES: usize = CHUNK_FRAMES * BYTES_PER_FRAME;
const FADE_IN_FRAMES: u64 = 1680; // ~35ms smooth anti-click fade-in
const FADE_OUT_FRAMES: usize = 960; // ~20ms anti-click decay tail on pause/skip
const GAIN_RAMP_STEP: f32 = 1.0 / 960.0; // ~20ms smooth volume/mute slew
const OPUS_MAX_FRAME_SAMPLES: usize = 5760; // max 120ms @ 48kHz

#[derive(Debug, Clone)]
pub enum AudioEvent {
    TrackFinished {
        generation: u64,
    },
    Error {
        generation: u64,
        message: String,
        had_audio: bool,
    },
    StreamCached {
        video_id: String,
        part_path: PathBuf,
        loudness_db: Option<f32>,
    },
}

/// Optional target for teeing a live HTTP stream directly into a `.part` cache file
/// during playback (single HTTP request — zero duplicate download bandwidth).
#[derive(Debug, Clone)]
pub struct StreamCacheTarget {
    pub video_id: String,
    pub part_path: PathBuf,
    pub loudness_db: Option<f32>,
}

// --- Real-time 10-Band RBJ Peaking Biquad Equalizer (zero external deps) ---

#[derive(Clone, Copy)]
struct BiquadCoeffs {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
}

impl BiquadCoeffs {
    fn unity() -> Self {
        Self {
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
        }
    }

    fn peaking(freq: f32, sample_rate: f32, q: f32, gain_db: f32) -> Self {
        if gain_db.abs() < 0.05 {
            return Self::unity();
        }
        let a = 10.0_f32.powf(gain_db / 40.0);
        let w0 = 2.0 * std::f32::consts::PI * (freq / sample_rate);
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / (2.0 * q);

        let b0 = 1.0 + alpha * a;
        let b1 = -2.0 * cos_w0;
        let b2 = 1.0 - alpha * a;
        let a0 = 1.0 + alpha / a;
        let a1 = -2.0 * cos_w0;
        let a2 = 1.0 - alpha / a;

        Self {
            b0: b0 / a0,
            b1: b1 / a0,
            b2: b2 / a0,
            a1: a1 / a0,
            a2: a2 / a0,
        }
    }
}

#[derive(Clone, Copy, Default)]
struct BiquadState {
    x1: f32,
    x2: f32,
    y1: f32,
    y2: f32,
}

impl BiquadState {
    #[inline]
    fn process(&mut self, x: f32, c: &BiquadCoeffs) -> f32 {
        let y = c.b0 * x + c.b1 * self.x1 + c.b2 * self.x2 - c.a1 * self.y1 - c.a2 * self.y2;
        self.x2 = self.x1;
        self.x1 = x;
        self.y2 = self.y1;
        self.y1 = y;
        y
    }
}

struct StereoEqBank {
    coeffs: [BiquadCoeffs; 10],
    left: [BiquadState; 10],
    right: [BiquadState; 10],
    last_bands: [f32; 10],
}

impl StereoEqBank {
    fn new() -> Self {
        Self {
            coeffs: [BiquadCoeffs::unity(); 10],
            left: [BiquadState::default(); 10],
            right: [BiquadState::default(); 10],
            last_bands: [0.0; 10],
        }
    }

    fn update_if_needed(&mut self, bands_db: [f32; 10]) {
        if bands_db == self.last_bands {
            return;
        }
        self.last_bands = bands_db;
        for (i, &freq) in EQ_FREQS.iter().enumerate() {
            let db = bands_db[i].clamp(-12.0, 12.0);
            self.coeffs[i] = BiquadCoeffs::peaking(freq, SAMPLE_RATE as f32, 1.41, db);
        }
    }

    #[inline]
    fn process_stereo(&mut self, mut l: f32, mut r: f32) -> (f32, f32) {
        for i in 0..10 {
            if self.last_bands[i].abs() >= 0.05 {
                let c = &self.coeffs[i];
                l = self.left[i].process(l, c);
                r = self.right[i].process(r, c);
            }
        }
        (l, r)
    }
}

// --- Runtime dlopen FFI to libopus.so.0 (0ms in-process Opus decode, zero -devel deps) ---

type OpusDecoderCreateFn =
    unsafe extern "C" fn(fs: i32, channels: c_int, error: *mut c_int) -> *mut c_void;
type OpusDecodeFloatFn = unsafe extern "C" fn(
    st: *mut c_void,
    data: *const u8,
    len: i32,
    pcm: *mut f32,
    frame_size: c_int,
    decode_fec: c_int,
) -> c_int;
type OpusDecoderDestroyFn = unsafe extern "C" fn(st: *mut c_void);

struct OpusLib {
    _handle: *mut c_void,
    create: OpusDecoderCreateFn,
    decode_float: OpusDecodeFloatFn,
    destroy: OpusDecoderDestroyFn,
}

unsafe impl Send for OpusLib {}
unsafe impl Sync for OpusLib {}

impl OpusLib {
    fn load() -> Option<Self> {
        let mut handle = ptr::null_mut();
        for name in ["libopus.so.0", "libopus.so"] {
            let cname = CString::new(name).ok()?;
            handle = unsafe { libc::dlopen(cname.as_ptr(), libc::RTLD_LAZY | libc::RTLD_LOCAL) };
            if !handle.is_null() {
                break;
            }
        }
        if handle.is_null() {
            return None;
        }
        unsafe fn load_sym<T>(handle: *mut c_void, sym: &str) -> Option<T> {
            let csym = CString::new(sym).ok()?;
            let ptr = libc::dlsym(handle, csym.as_ptr());
            if ptr.is_null() {
                return None;
            }
            Some(std::mem::transmute_copy(&ptr))
        }
        unsafe {
            Some(Self {
                _handle: handle,
                create: load_sym(handle, "opus_decoder_create")?,
                decode_float: load_sym(handle, "opus_decode_float")?,
                destroy: load_sym(handle, "opus_decoder_destroy")?,
            })
        }
    }

    fn create_decoder(&self, sample_rate: i32, channels: c_int) -> Option<OpusDecoder<'_>> {
        let mut err: c_int = 0;
        let ptr = unsafe { (self.create)(sample_rate, channels, &mut err) };
        if ptr.is_null() || err != 0 {
            return None;
        }
        Some(OpusDecoder {
            lib: self,
            ptr,
            channels: channels as usize,
        })
    }
}

struct OpusDecoder<'a> {
    lib: &'a OpusLib,
    ptr: *mut c_void,
    channels: usize,
}

impl<'a> OpusDecoder<'a> {
    fn decode_f32(&mut self, packet: &[u8], out: &mut [f32]) -> Result<usize, c_int> {
        let max_frames = (out.len() / self.channels.max(1)) as c_int;
        let rc = unsafe {
            (self.lib.decode_float)(
                self.ptr,
                packet.as_ptr(),
                packet.len() as i32,
                out.as_mut_ptr(),
                max_frames,
                0,
            )
        };
        if rc < 0 {
            Err(rc)
        } else {
            Ok(rc as usize)
        }
    }
}

impl<'a> Drop for OpusDecoder<'a> {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            unsafe {
                (self.lib.destroy)(self.ptr);
            }
            self.ptr = ptr::null_mut();
        }
    }
}

// --- Runtime dlopen FFI to libpulse-simple.so.0 (PipeWire PulseAudio compat, low-latency attr) ---

#[repr(C)]
struct PaSampleSpec {
    format: c_int, // PA_SAMPLE_FLOAT32LE = 5
    rate: u32,
    channels: u8,
}

#[repr(C)]
struct PaBufferAttr {
    maxlength: u32,
    tlength: u32,
    prebuf: u32,
    minreq: u32,
    fragsize: u32,
}

type PaSimpleNewFn = unsafe extern "C" fn(
    server: *const c_char,
    name: *const c_char,
    dir: c_int, // PA_STREAM_PLAYBACK = 1
    dev: *const c_char,
    stream_name: *const c_char,
    ss: *const PaSampleSpec,
    map: *const c_void,
    attr: *const PaBufferAttr,
    error: *mut c_int,
) -> *mut c_void;

type PaSimpleWriteFn = unsafe extern "C" fn(
    s: *mut c_void,
    data: *const c_void,
    bytes: usize,
    error: *mut c_int,
) -> c_int;

type PaSimpleFlushFn = unsafe extern "C" fn(s: *mut c_void, error: *mut c_int) -> c_int;
type PaSimpleDrainFn = unsafe extern "C" fn(s: *mut c_void, error: *mut c_int) -> c_int;
type PaSimpleFreeFn = unsafe extern "C" fn(s: *mut c_void);

struct PulseSimpleLib {
    _handle: *mut c_void,
    pa_simple_new: PaSimpleNewFn,
    pa_simple_write: PaSimpleWriteFn,
    pa_simple_flush: PaSimpleFlushFn,
    pa_simple_drain: PaSimpleDrainFn,
    pa_simple_free: PaSimpleFreeFn,
}

unsafe impl Send for PulseSimpleLib {}
unsafe impl Sync for PulseSimpleLib {}

impl PulseSimpleLib {
    fn load() -> Result<Self, String> {
        let candidates = ["libpulse-simple.so.0", "libpulse-simple.so"];
        let mut handle = ptr::null_mut();
        for name in candidates {
            let cname = CString::new(name).unwrap();
            handle = unsafe { libc::dlopen(cname.as_ptr(), libc::RTLD_LAZY | libc::RTLD_LOCAL) };
            if !handle.is_null() {
                break;
            }
        }
        if handle.is_null() {
            return Err("Failed to load libpulse-simple.so.0".into());
        }

        unsafe fn load_sym<T>(handle: *mut c_void, sym: &str) -> Result<T, String> {
            let csym = CString::new(sym).unwrap();
            let ptr = libc::dlsym(handle, csym.as_ptr());
            if ptr.is_null() {
                return Err(format!("Symbol not found: {sym}"));
            }
            Ok(std::mem::transmute_copy(&ptr))
        }

        unsafe {
            Ok(Self {
                _handle: handle,
                pa_simple_new: load_sym(handle, "pa_simple_new")?,
                pa_simple_write: load_sym(handle, "pa_simple_write")?,
                pa_simple_flush: load_sym(handle, "pa_simple_flush")?,
                pa_simple_drain: load_sym(handle, "pa_simple_drain")?,
                pa_simple_free: load_sym(handle, "pa_simple_free")?,
            })
        }
    }

    fn open_playback(&self) -> Result<PulseStream<'_>, String> {
        let app_name = CString::new("KMusic").unwrap();
        let stream_name = CString::new("YouTube Music").unwrap();
        let ss = PaSampleSpec {
            format: 5, // PA_SAMPLE_FLOAT32LE
            rate: SAMPLE_RATE,
            channels: CHANNELS,
        };
        // Explicit low-latency PipeWire/PulseAudio buffer:
        // 48000 Hz * 2ch * 4B = 384,000 B/s -> 80ms target buffer, 20ms prebuf!
        // Avoids PulseAudio's default 500-2000ms pre-buffering delay on track start.
        let attr = PaBufferAttr {
            maxlength: u32::MAX,
            tlength: 30_720, // ~80 ms
            prebuf: 7_680,   // ~20 ms before audio starts playing
            minreq: 4_096,   // ~10.6 ms refill chunk
            fragsize: u32::MAX,
        };
        let mut err: c_int = 0;
        let ptr = unsafe {
            (self.pa_simple_new)(
                ptr::null(),
                app_name.as_ptr(),
                1, // PA_STREAM_PLAYBACK
                ptr::null(),
                stream_name.as_ptr(),
                &ss,
                ptr::null(),
                &attr,
                &mut err,
            )
        };
        if ptr.is_null() {
            return Err(format!("Failed to open PipeWire/PulseAudio output (code {err})"));
        }
        Ok(PulseStream { lib: self, ptr })
    }
}

struct PulseStream<'a> {
    lib: &'a PulseSimpleLib,
    ptr: *mut c_void,
}

impl<'a> PulseStream<'a> {
    fn write(&self, bytes: &[u8]) -> Result<(), c_int> {
        let mut err: c_int = 0;
        let rc = unsafe {
            (self.lib.pa_simple_write)(
                self.ptr,
                bytes.as_ptr() as *const c_void,
                bytes.len(),
                &mut err,
            )
        };
        if rc < 0 {
            Err(err)
        } else {
            Ok(())
        }
    }

    fn flush(&self) {
        let mut err: c_int = 0;
        unsafe {
            (self.lib.pa_simple_flush)(self.ptr, &mut err);
        }
    }

    fn drain(&self) {
        let mut err: c_int = 0;
        unsafe {
            (self.lib.pa_simple_drain)(self.ptr, &mut err);
        }
    }
}

impl<'a> Drop for PulseStream<'a> {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            unsafe {
                (self.lib.pa_simple_free)(self.ptr);
            }
            self.ptr = ptr::null_mut();
        }
    }
}

// --- Resumable HTTP Range Reader (recovers transparently from googlevideo mid-stream drops) ---

struct ResumableHttpReader {
    http: Client,
    url: String,
    user_agent: String,
    resp: Option<reqwest::blocking::Response>,
    bytes_read: u64,
    total_len: Option<u64>,
    generation: Arc<AtomicU64>,
    my_gen: u64,
}

impl ResumableHttpReader {
    fn new(
        http: Client,
        url: String,
        user_agent: String,
        initial_resp: reqwest::blocking::Response,
        generation: Arc<AtomicU64>,
        my_gen: u64,
    ) -> Self {
        let total_len = initial_resp.content_length();
        Self {
            http,
            url,
            user_agent,
            resp: Some(initial_resp),
            bytes_read: 0,
            total_len,
            generation,
            my_gen,
        }
    }

    fn reconnect_from_offset(&mut self) -> io::Result<()> {
        const BACKOFF_MS: [u64; 4] = [150, 400, 800, 1500];
        let mut last_err = io::Error::new(io::ErrorKind::ConnectionReset, "stream reconnect failed");

        for delay in BACKOFF_MS {
            if self.generation.load(Ordering::Relaxed) != self.my_gen {
                return Err(io::Error::new(io::ErrorKind::Interrupted, "superseded"));
            }
            let range_hdr = format!("bytes={}-", self.bytes_read);
            let res = self
                .http
                .get(&self.url)
                .header("User-Agent", &self.user_agent)
                .header("Range", range_hdr)
                .send();
            match res {
                Ok(r) if r.status() == reqwest::StatusCode::PARTIAL_CONTENT => {
                    self.resp = Some(r);
                    return Ok(());
                }
                Ok(r) if r.status().is_success() && self.bytes_read == 0 => {
                    if self.total_len.is_none() {
                        self.total_len = r.content_length();
                    }
                    self.resp = Some(r);
                    return Ok(());
                }
                Ok(r) => {
                    let code = r.status().as_u16();
                    last_err = io::Error::other(format!("HTTP {code} on range resume"));
                    // 403/404/410 means URL expired or forbidden -> fail fast so controller can re-resolve
                    if matches!(code, 403 | 404 | 410) {
                        return Err(last_err);
                    }
                }
                Err(e) => {
                    last_err = io::Error::other(e.to_string());
                }
            }
            // Interruptible backoff sleep (15ms steps so track skip cancels instantly)
            let mut slept = 0u64;
            while slept < delay {
                if self.generation.load(Ordering::Relaxed) != self.my_gen {
                    return Err(io::Error::new(io::ErrorKind::Interrupted, "superseded"));
                }
                thread::sleep(Duration::from_millis(15));
                slept += 15;
            }
        }
        Err(last_err)
    }
}

impl Read for ResumableHttpReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.generation.load(Ordering::Relaxed) != self.my_gen {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "superseded"));
        }
        if let Some(total) = self.total_len {
            if self.bytes_read >= total {
                return Ok(0);
            }
        }

        let mut retries = 0u8;
        loop {
            if self.generation.load(Ordering::Relaxed) != self.my_gen {
                return Err(io::Error::new(io::ErrorKind::Interrupted, "superseded"));
            }
            let read_res = match self.resp.as_mut() {
                Some(r) => r.read(buf),
                None => Err(io::Error::new(
                    io::ErrorKind::ConnectionReset,
                    "disconnected",
                )),
            };
            match read_res {
                Ok(0) => {
                    // If server closed cleanly before sending all declared bytes, resume via Range
                    if let Some(total) = self.total_len {
                        if self.bytes_read < total && retries < 3 {
                            retries += 1;
                            self.resp = None;
                            self.reconnect_from_offset()?;
                            continue;
                        }
                    }
                    return Ok(0);
                }
                Ok(n) => {
                    self.bytes_read += n as u64;
                    return Ok(n);
                }
                Err(e) => {
                    if self.generation.load(Ordering::Relaxed) != self.my_gen {
                        return Err(io::Error::new(io::ErrorKind::Interrupted, "superseded"));
                    }
                    if retries >= 3 {
                        return Err(e);
                    }
                    retries += 1;
                    self.resp = None;
                    self.reconnect_from_offset()?;
                }
            }
        }
    }
}

// --- Single-stream HTTP Reader that tees raw bytes directly into a .part cache file ---

struct TeeCacheReader<R: Read> {
    inner: R,
    part_file: Option<File>,
    part_path: Option<PathBuf>,
    generation: Arc<AtomicU64>,
    my_gen: u64,
    bytes_written: u64,
    reached_eof: bool,
    write_failed: bool,
}

impl<R: Read> TeeCacheReader<R> {
    fn new(
        inner: R,
        part_path: Option<PathBuf>,
        generation: Arc<AtomicU64>,
        my_gen: u64,
    ) -> Self {
        let part_file = part_path.as_ref().and_then(|p| File::create(p).ok());
        Self {
            inner,
            part_file,
            part_path,
            generation,
            my_gen,
            bytes_written: 0,
            reached_eof: false,
            write_failed: false,
        }
    }

    fn finalize_if_complete(mut self) -> Option<PathBuf> {
        if let Some(mut f) = self.part_file.take() {
            let _ = f.flush();
        }
        let path = self.part_path.take()?;
        if self.reached_eof && !self.write_failed && self.bytes_written >= 8192 {
            Some(path)
        } else {
            let _ = fs::remove_file(&path);
            None
        }
    }
}

impl<R: Read> Read for TeeCacheReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.generation.load(Ordering::Relaxed) != self.my_gen {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "superseded"));
        }
        let n = self.inner.read(buf)?;
        if n == 0 {
            self.reached_eof = true;
            return Ok(0);
        }
        if !self.write_failed {
            if let Some(ref mut f) = self.part_file {
                if f.write_all(&buf[..n]).is_ok() {
                    self.bytes_written += n as u64;
                } else {
                    self.write_failed = true;
                }
            }
        }
        Ok(n)
    }
}

impl<R: Read> Drop for TeeCacheReader<R> {
    fn drop(&mut self) {
        self.part_file.take();
        if let Some(ref p) = self.part_path {
            let _ = fs::remove_file(p);
        }
    }
}

// --- Public AudioEngine ---

pub struct AudioEngine {
    generation: Arc<AtomicU64>,
    paused: Arc<AtomicBool>,
    muted: Arc<AtomicBool>,
    volume_bits: Arc<AtomicU32>,
    loudness_gain_bits: Arc<AtomicU32>,
    eq_enabled: Arc<AtomicBool>,
    eq_bands: Arc<[AtomicU32; 10]>,
    position_bits: Arc<AtomicU64>,
    active_child: Arc<Mutex<Option<Child>>>,
    pulse_lib: Option<Arc<PulseSimpleLib>>,
    opus_lib: Option<Arc<OpusLib>>,
    http: Client,
    event_tx: Sender<AudioEvent>,
}

impl AudioEngine {
    pub fn new(
        initial_volume: f32,
        initial_muted: bool,
        eq_enabled: bool,
        eq_bands_db: [f32; 10],
        event_tx: Sender<AudioEvent>,
    ) -> Self {
        let pulse_lib = PulseSimpleLib::load().ok().map(Arc::new);
        let opus_lib = OpusLib::load().map(Arc::new);
        let http = Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .tcp_keepalive(Duration::from_secs(20))
            .pool_idle_timeout(Duration::from_secs(120))
            .build()
            .expect("failed to build audio stream client");
        let eq_bands = Arc::new(std::array::from_fn(|i| {
            AtomicU32::new(eq_bands_db[i].clamp(-12.0, 12.0).to_bits())
        }));
        Self {
            generation: Arc::new(AtomicU64::new(0)),
            paused: Arc::new(AtomicBool::new(false)),
            muted: Arc::new(AtomicBool::new(initial_muted)),
            volume_bits: Arc::new(AtomicU32::new(initial_volume.clamp(0.0, 1.0).to_bits())),
            loudness_gain_bits: Arc::new(AtomicU32::new(1.0_f32.to_bits())),
            eq_enabled: Arc::new(AtomicBool::new(eq_enabled)),
            eq_bands,
            position_bits: Arc::new(AtomicU64::new(0.0f64.to_bits())),
            active_child: Arc::new(Mutex::new(None)),
            pulse_lib,
            opus_lib,
            http,
            event_tx,
        }
    }

    pub fn play_source(
        &self,
        source: String,
        is_local: bool,
        start_secs: f64,
        user_agent: Option<String>,
        loudness_gain: f32,
        cache_target: Option<StreamCacheTarget>,
    ) -> u64 {
        let gen = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        self.paused.store(false, Ordering::SeqCst);
        self.loudness_gain_bits
            .store(loudness_gain.clamp(0.2, 1.5).to_bits(), Ordering::SeqCst);
        self.position_bits
            .store(start_secs.max(0.0).to_bits(), Ordering::SeqCst);
        self.kill_active_child_async();

        let generation = Arc::clone(&self.generation);
        let paused = Arc::clone(&self.paused);
        let muted = Arc::clone(&self.muted);
        let volume_bits = Arc::clone(&self.volume_bits);
        let loudness_gain_bits = Arc::clone(&self.loudness_gain_bits);
        let eq_enabled = Arc::clone(&self.eq_enabled);
        let eq_bands = Arc::clone(&self.eq_bands);
        let position_bits = Arc::clone(&self.position_bits);
        let active_child = Arc::clone(&self.active_child);
        let pulse_lib = self.pulse_lib.clone();
        let opus_lib = self.opus_lib.clone();
        let http = self.http.clone();
        let event_tx = self.event_tx.clone();

        thread::Builder::new()
            .name(format!("kmusic-audio-{gen}"))
            .spawn(move || {
                run_playback_worker(
                    gen,
                    source,
                    is_local,
                    start_secs.max(0.0),
                    user_agent,
                    cache_target,
                    generation,
                    paused,
                    muted,
                    volume_bits,
                    loudness_gain_bits,
                    eq_enabled,
                    eq_bands,
                    position_bits,
                    active_child,
                    pulse_lib,
                    opus_lib,
                    http,
                    event_tx,
                );
            })
            .ok();

        gen
    }

    pub fn set_paused(&self, p: bool) {
        self.paused.store(p, Ordering::SeqCst);
    }

    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::SeqCst)
    }

    pub fn set_volume(&self, v: f32) {
        self.volume_bits
            .store(v.clamp(0.0, 1.0).to_bits(), Ordering::SeqCst);
    }

    pub fn set_muted(&self, m: bool) {
        self.muted.store(m, Ordering::SeqCst);
    }

    pub fn set_loudness_gain(&self, gain: f32) {
        self.loudness_gain_bits
            .store(gain.clamp(0.2, 1.5).to_bits(), Ordering::Relaxed);
    }

    pub fn set_eq(&self, enabled: bool, bands_db: [f32; 10]) {
        self.eq_enabled.store(enabled, Ordering::Relaxed);
        for (i, &db) in bands_db.iter().enumerate() {
            self.eq_bands[i].store(db.clamp(-12.0, 12.0).to_bits(), Ordering::Relaxed);
        }
    }

    pub fn position_secs(&self) -> f64 {
        f64::from_bits(self.position_bits.load(Ordering::Relaxed))
    }

    pub fn stop(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        self.paused.store(false, Ordering::SeqCst);
        self.position_bits.store(0.0f64.to_bits(), Ordering::SeqCst);
        self.kill_active_child_async();
    }

    /// Terminates any active ffmpeg child without blocking the caller on `wait()`.
    fn kill_active_child_async(&self) {
        if let Ok(mut guard) = self.active_child.lock() {
            if let Some(mut child) = guard.take() {
                let _ = child.kill();
                thread::spawn(move || {
                    let _ = child.wait();
                });
            }
        }
    }
}

impl Drop for AudioEngine {
    fn drop(&mut self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        if let Ok(mut guard) = self.active_child.lock() {
            if let Some(mut child) = guard.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }
}

struct DspContext<'a> {
    my_gen: u64,
    start_secs: f64,
    generation: &'a AtomicU64,
    paused: &'a AtomicBool,
    muted: &'a AtomicBool,
    volume_bits: &'a AtomicU32,
    loudness_gain_bits: &'a AtomicU32,
    eq_enabled: &'a AtomicBool,
    eq_bands: &'a [AtomicU32; 10],
    position_bits: &'a AtomicU64,
    eq: StereoEqBank,
    frames_written: u64,
    fade_frames_done: u64,
    smoothed_gain: f32,
    last_frame: (f32, f32),
    was_paused: bool,
    out_bytes: Vec<u8>,
}

/// Generates a ~20ms linear anti-click fade-out tail from `last_frame` down to silence.
fn build_fade_out_tail(last_frame: (f32, f32), frames: usize) -> Vec<u8> {
    if last_frame.0.abs() < 1e-4 && last_frame.1.abs() < 1e-4 {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(frames * BYTES_PER_FRAME);
    let denom = frames.max(1) as f32;
    for i in 0..frames {
        let scale = 1.0 - ((i + 1) as f32 / denom);
        out.extend_from_slice(&soft_clip(last_frame.0 * scale).to_le_bytes());
        out.extend_from_slice(&soft_clip(last_frame.1 * scale).to_le_bytes());
    }
    out
}

#[inline]
fn slew_gain(current: f32, target: f32, step: f32) -> f32 {
    let diff = target - current;
    if diff.abs() <= step {
        target
    } else if diff > 0.0 {
        current + step
    } else {
        current - step
    }
}

impl<'a> DspContext<'a> {
    #[allow(clippy::too_many_arguments)]
    fn new(
        my_gen: u64,
        start_secs: f64,
        generation: &'a AtomicU64,
        paused: &'a AtomicBool,
        muted: &'a AtomicBool,
        volume_bits: &'a AtomicU32,
        loudness_gain_bits: &'a AtomicU32,
        eq_enabled: &'a AtomicBool,
        eq_bands: &'a [AtomicU32; 10],
        position_bits: &'a AtomicU64,
    ) -> Self {
        Self {
            my_gen,
            start_secs,
            generation,
            paused,
            muted,
            volume_bits,
            loudness_gain_bits,
            eq_enabled,
            eq_bands,
            position_bits,
            eq: StereoEqBank::new(),
            frames_written: 0,
            fade_frames_done: 0,
            smoothed_gain: 0.0,
            last_frame: (0.0, 0.0),
            was_paused: false,
            out_bytes: Vec::with_capacity(CHUNK_BYTES * 4),
        }
    }

    fn write_anti_click_fade_out(&mut self, stream: &PulseStream<'_>) {
        let tail = build_fade_out_tail(self.last_frame, FADE_OUT_FRAMES);
        if !tail.is_empty() {
            let _ = stream.write(&tail);
        }
        self.last_frame = (0.0, 0.0);
        self.smoothed_gain = 0.0;
    }

    fn wait_if_paused(&mut self, stream: &PulseStream<'_>) -> bool {
        loop {
            if self.generation.load(Ordering::SeqCst) != self.my_gen {
                if !self.was_paused {
                    self.write_anti_click_fade_out(stream);
                }
                stream.flush();
                return false;
            }
            if !self.paused.load(Ordering::SeqCst) {
                if self.was_paused {
                    self.was_paused = false;
                    self.fade_frames_done = 0;
                    self.smoothed_gain = 0.0;
                }
                return true;
            }
            if !self.was_paused {
                self.write_anti_click_fade_out(stream);
                stream.flush();
                self.was_paused = true;
            }
            thread::sleep(Duration::from_millis(15));
        }
    }

    /// Processes interleaved stereo f32 frames in ~10.6ms slices and writes to PulseAudio.
    fn write_interleaved_stereo(
        &mut self,
        stream: &PulseStream<'_>,
        interleaved: &[f32],
    ) -> Result<bool, String> {
        let mut offset = 0usize;
        let slice_floats = CHUNK_FRAMES * 2;
        while offset + 2 <= interleaved.len() {
            if !self.wait_if_paused(stream) {
                return Ok(false); // superseded
            }
            let end = (offset + slice_floats).min(interleaved.len() - (interleaved.len() % 2));
            let chunk = &interleaved[offset..end];
            offset = end;

            let loud_gain =
                f32::from_bits(self.loudness_gain_bits.load(Ordering::Relaxed)).clamp(0.2, 1.5);
            let gain = if self.muted.load(Ordering::Relaxed) {
                0.0
            } else {
                let v = f32::from_bits(self.volume_bits.load(Ordering::Relaxed)).clamp(0.0, 1.0);
                if v <= 0.001 {
                    0.0
                } else {
                    v * v * loud_gain
                }
            };

            let use_eq = self.eq_enabled.load(Ordering::Relaxed);
            if use_eq {
                let bands: [f32; 10] =
                    std::array::from_fn(|i| f32::from_bits(self.eq_bands[i].load(Ordering::Relaxed)));
                self.eq.update_if_needed(bands);
            }

            self.out_bytes.clear();
            self.out_bytes.reserve(chunk.len() * 4);
            for &[mut l, mut r] in chunk.as_chunks::<2>().0 {
                if use_eq {
                    (l, r) = self.eq.process_stereo(l, r);
                }
                let fade = if self.fade_frames_done < FADE_IN_FRAMES {
                    self.fade_frames_done += 1;
                    self.fade_frames_done as f32 / FADE_IN_FRAMES as f32
                } else {
                    1.0
                };
                self.smoothed_gain = slew_gain(self.smoothed_gain, gain, GAIN_RAMP_STEP);
                let g = self.smoothed_gain * fade;
                let out_l = soft_clip(l * g);
                let out_r = soft_clip(r * g);
                self.last_frame = (out_l, out_r);
                self.out_bytes.extend_from_slice(&out_l.to_le_bytes());
                self.out_bytes.extend_from_slice(&out_r.to_le_bytes());
            }

            if stream.write(&self.out_bytes).is_err() {
                return Err("Audio write error (PipeWire)".into());
            }

            self.frames_written += (chunk.len() / 2) as u64;
            let pos = self.start_secs + (self.frames_written as f64 / SAMPLE_RATE as f64);
            self.position_bits.store(pos.to_bits(), Ordering::Relaxed);
        }
        Ok(true)
    }
}

enum NativeOutcome {
    Finished,
    Superseded,
    FallbackToFfmpeg,
    FatalError { message: String, had_audio: bool },
}

#[allow(clippy::too_many_arguments)]
fn run_playback_worker(
    my_gen: u64,
    source: String,
    is_local: bool,
    start_secs: f64,
    user_agent: Option<String>,
    cache_target: Option<StreamCacheTarget>,
    generation: Arc<AtomicU64>,
    paused: Arc<AtomicBool>,
    muted: Arc<AtomicBool>,
    volume_bits: Arc<AtomicU32>,
    loudness_gain_bits: Arc<AtomicU32>,
    eq_enabled: Arc<AtomicBool>,
    eq_bands: Arc<[AtomicU32; 10]>,
    position_bits: Arc<AtomicU64>,
    active_child: Arc<Mutex<Option<Child>>>,
    pulse_lib: Option<Arc<PulseSimpleLib>>,
    opus_lib: Option<Arc<OpusLib>>,
    http: Client,
    event_tx: Sender<AudioEvent>,
) {
    let Some(lib) = pulse_lib else {
        let _ = event_tx.send(AudioEvent::Error {
            generation: my_gen,
            message: "PipeWire/PulseAudio library (libpulse-simple.so.0) not found".into(),
            had_audio: false,
        });
        return;
    };

    let stream = match lib.open_playback() {
        Ok(s) => s,
        Err(e) => {
            let _ = event_tx.send(AudioEvent::Error {
                generation: my_gen,
                message: e,
                had_audio: false,
            });
            return;
        }
    };

    // Fast native in-process decode path (~2-5ms local, ~0ms ffmpeg spawn overhead on streams!)
    // Remote mid-track seek (>0.25s) uses ffmpeg's HTTP Range seek directly.
    if is_local || start_secs <= 0.25 {
        let mut dsp = DspContext::new(
            my_gen,
            start_secs,
            &generation,
            &paused,
            &muted,
            &volume_bits,
            &loudness_gain_bits,
            &eq_enabled,
            &eq_bands,
            &position_bits,
        );
        let outcome = if is_local {
            play_native_local(&source, start_secs, opus_lib.as_deref(), &stream, &mut dsp)
        } else {
            play_native_remote(
                &source,
                user_agent.as_deref(),
                cache_target.as_ref(),
                &http,
                opus_lib.as_deref(),
                &stream,
                &mut dsp,
                &generation,
                my_gen,
                &event_tx,
            )
        };

        match outcome {
            NativeOutcome::Finished => {
                stream.drain();
                if generation.load(Ordering::SeqCst) == my_gen {
                    let _ = event_tx.send(AudioEvent::TrackFinished { generation: my_gen });
                }
                return;
            }
            NativeOutcome::Superseded => {
                stream.flush();
                return;
            }
            NativeOutcome::FatalError { message, had_audio } => {
                if generation.load(Ordering::SeqCst) == my_gen {
                    let _ = event_tx.send(AudioEvent::Error {
                        generation: my_gen,
                        message,
                        had_audio,
                    });
                }
                return;
            }
            NativeOutcome::FallbackToFfmpeg => {
                if generation.load(Ordering::SeqCst) != my_gen {
                    return;
                }
            }
        }
    }

    // Fallback: ffmpeg decode pipeline (handles remote seeks, non-48kHz files, exotic codecs)
    run_ffmpeg_playback(
        my_gen,
        &source,
        is_local,
        start_secs,
        user_agent.as_deref(),
        &stream,
        &generation,
        &paused,
        &muted,
        &volume_bits,
        &loudness_gain_bits,
        &eq_enabled,
        &eq_bands,
        &position_bits,
        &active_child,
        &event_tx,
    );
}

fn play_native_local(
    path: &str,
    start_secs: f64,
    opus_lib: Option<&OpusLib>,
    stream: &PulseStream<'_>,
    dsp: &mut DspContext<'_>,
) -> NativeOutcome {
    let Ok(file) = File::open(path) else {
        return NativeOutcome::FallbackToFfmpeg;
    };
    let mut hint = Hint::new();
    if let Some(ext) = std::path::Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
    {
        if ext != "audio" {
            hint.with_extension(ext);
        }
    }
    let mss = MediaSourceStream::new(Box::new(file), MediaSourceStreamOptions::default());
    decode_symphonia_stream(mss, &hint, start_secs, opus_lib, stream, dsp)
}

#[allow(clippy::too_many_arguments)]
fn play_native_remote(
    url: &str,
    user_agent: Option<&str>,
    cache_target: Option<&StreamCacheTarget>,
    http: &Client,
    opus_lib: Option<&OpusLib>,
    stream: &PulseStream<'_>,
    dsp: &mut DspContext<'_>,
    generation: &Arc<AtomicU64>,
    my_gen: u64,
    event_tx: &Sender<AudioEvent>,
) -> NativeOutcome {
    let ua = user_agent
        .unwrap_or("Mozilla/5.0 (X11; Linux x86_64; rv:136.0) Gecko/20100101 Firefox/136.0");
    let resp = match http.get(url).header("User-Agent", ua).send() {
        Ok(r) => r,
        Err(e) => {
            return NativeOutcome::FatalError {
                message: format!("Audio stream connection error: {e}"),
                had_audio: false,
            };
        }
    };
    if !resp.status().is_success() {
        let code = resp.status().as_u16();
        let msg = if code == 403 {
            "Audio stream rejected (HTTP 403 Forbidden)".into()
        } else {
            format!("Audio stream error (HTTP {code})")
        };
        return NativeOutcome::FatalError {
            message: msg,
            had_audio: false,
        };
    }

    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();

    let mut hint = Hint::new();
    if content_type.contains("webm") {
        hint.with_extension("webm");
    } else if content_type.contains("mp4") || content_type.contains("m4a") {
        hint.with_extension("m4a");
    }

    let part_path = cache_target.map(|c| c.part_path.clone());
    let resumable = ResumableHttpReader::new(
        http.clone(),
        url.to_string(),
        ua.to_string(),
        resp,
        Arc::clone(generation),
        my_gen,
    );
    // Wrap resumable reader in TeeCacheReader so playback, Range resume & disk caching stay 100% synced
    let tee_shared = Arc::new(Mutex::new(Some(TeeCacheReader::new(
        resumable,
        part_path,
        Arc::clone(generation),
        my_gen,
    ))));

    struct SharedTeeReader(Arc<Mutex<Option<TeeCacheReader<ResumableHttpReader>>>>);
    impl Read for SharedTeeReader {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let mut guard = self
                .0
                .lock()
                .map_err(|_| io::Error::other("tee lock poisoned"))?;
            let Some(ref mut inner) = *guard else {
                return Ok(0);
            };
            inner.read(buf)
        }
    }

    let mss = MediaSourceStream::new(
        Box::new(ReadOnlySource::new(SharedTeeReader(Arc::clone(&tee_shared)))),
        MediaSourceStreamOptions::default(),
    );

    let outcome = decode_symphonia_stream(mss, &hint, 0.0, opus_lib, stream, dsp);

    if matches!(outcome, NativeOutcome::Finished) {
        if let Some(target) = cache_target {
            if let Ok(mut guard) = tee_shared.lock() {
                if let Some(mut tee) = guard.take() {
                    // Drain any trailing Matroska Cues bytes (<64KB) so the cached file is 100% complete
                    let mut drain_buf = [0u8; 8192];
                    while !tee.reached_eof {
                        match tee.read(&mut drain_buf) {
                            Ok(0) | Err(_) => break,
                            Ok(_) => {}
                        }
                    }
                    if let Some(committed_part) = tee.finalize_if_complete() {
                        let _ = event_tx.send(AudioEvent::StreamCached {
                            video_id: target.video_id.clone(),
                            part_path: committed_part,
                            loudness_db: target.loudness_db,
                        });
                    }
                }
            }
        }
    } else if let Ok(mut guard) = tee_shared.lock() {
        // Drops TeeCacheReader -> removes incomplete .part file
        guard.take();
    }

    outcome
}

fn decode_symphonia_stream(
    mss: MediaSourceStream,
    hint: &Hint,
    start_secs: f64,
    opus_lib: Option<&OpusLib>,
    stream: &PulseStream<'_>,
    dsp: &mut DspContext<'_>,
) -> NativeOutcome {
    let probed = match symphonia::default::get_probe().format(
        hint,
        mss,
        &FormatOptions {
            enable_gapless: true,
            ..Default::default()
        },
        &MetadataOptions::default(),
    ) {
        Ok(p) => p,
        Err(_) => return NativeOutcome::FallbackToFfmpeg,
    };

    let mut format = probed.format;
    let Some(track) = format
        .tracks()
        .iter()
        .find(|t| t.codec_params.codec != symphonia::core::codecs::CODEC_TYPE_NULL)
        .cloned()
    else {
        return NativeOutcome::FallbackToFfmpeg;
    };

    let track_id = track.id;
    let codec = track.codec_params.codec;
    let channels = track
        .codec_params
        .channels
        .map(|c| c.count())
        .unwrap_or(2);
    let sample_rate = track.codec_params.sample_rate.unwrap_or(SAMPLE_RATE);

    // Seek locally when requested
    if start_secs > 0.25 {
        let secs = start_secs.floor() as u64;
        let frac = start_secs - secs as f64;
        if format
            .seek(
                SeekMode::Coarse,
                SeekTo::Time {
                    time: Time::new(secs, frac),
                    track_id: Some(track_id),
                },
            )
            .is_err()
        {
            return NativeOutcome::FallbackToFfmpeg;
        }
    }

    // Fast path 1: Native libopus.so.0 (48kHz stereo — exact YouTube Opus 251 & .opus format!)
    if codec == CODEC_TYPE_OPUS {
        let Some(olib) = opus_lib else {
            return NativeOutcome::FallbackToFfmpeg;
        };
        let dec_ch = if channels == 1 { 1 } else { 2 };
        let Some(mut dec) = olib.create_decoder(SAMPLE_RATE as i32, dec_ch) else {
            return NativeOutcome::FallbackToFfmpeg;
        };
        let mut pcm_buf = vec![0.0_f32; OPUS_MAX_FRAME_SAMPLES * dec_ch as usize];
        let mut stereo_buf = Vec::with_capacity(OPUS_MAX_FRAME_SAMPLES * 2);

        loop {
            if !dsp.wait_if_paused(stream) {
                return NativeOutcome::Superseded;
            }
            let packet = match format.next_packet() {
                Ok(p) => p,
                Err(SymphoniaError::IoError(ref e))
                    if e.kind() == io::ErrorKind::UnexpectedEof =>
                {
                    break;
                }
                Err(SymphoniaError::IoError(ref e))
                    if e.kind() == io::ErrorKind::Interrupted =>
                {
                    return NativeOutcome::Superseded;
                }
                Err(SymphoniaError::ResetRequired) => continue,
                Err(e) => {
                    if dsp.frames_written == 0 {
                        return NativeOutcome::FallbackToFfmpeg;
                    }
                    return NativeOutcome::FatalError {
                        message: format!("Stream read error: {e}"),
                        had_audio: true,
                    };
                }
            };
            if packet.track_id() != track_id || packet.data.is_empty() {
                continue;
            }
            let Ok(n_frames) = dec.decode_f32(&packet.data, &mut pcm_buf) else {
                continue;
            };
            if n_frames == 0 {
                continue;
            }
            let slice = if dec_ch == 2 {
                &pcm_buf[..n_frames * 2]
            } else {
                stereo_buf.clear();
                for &s in &pcm_buf[..n_frames] {
                    stereo_buf.push(s);
                    stereo_buf.push(s);
                }
                &stereo_buf[..]
            };
            match dsp.write_interleaved_stereo(stream, slice) {
                Ok(true) => {}
                Ok(false) => return NativeOutcome::Superseded,
                Err(msg) => {
                    return NativeOutcome::FatalError {
                        message: msg,
                        had_audio: dsp.frames_written > 0,
                    };
                }
            }
        }
        return if dsp.frames_written > 0 {
            NativeOutcome::Finished
        } else {
            NativeOutcome::FallbackToFfmpeg
        };
    }

    // Fast path 2: Symphonia pure-Rust decoder for 48kHz AAC/MP3/FLAC/Vorbis/WAV
    if sample_rate != SAMPLE_RATE {
        return NativeOutcome::FallbackToFfmpeg;
    }
    let Ok(mut decoder) =
        symphonia::default::get_codecs().make(&track.codec_params, &DecoderOptions::default())
    else {
        return NativeOutcome::FallbackToFfmpeg;
    };

    let mut sample_buf: Option<SampleBuffer<f32>> = None;
    let mut stereo_buf = Vec::new();

    loop {
        if !dsp.wait_if_paused(stream) {
            return NativeOutcome::Superseded;
        }
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(SymphoniaError::IoError(ref e)) if e.kind() == io::ErrorKind::UnexpectedEof => {
                break;
            }
            Err(SymphoniaError::IoError(ref e)) if e.kind() == io::ErrorKind::Interrupted => {
                return NativeOutcome::Superseded;
            }
            Err(_) => {
                if dsp.frames_written == 0 {
                    return NativeOutcome::FallbackToFfmpeg;
                }
                break;
            }
        };
        if packet.track_id() != track_id {
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(d) => d,
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(_) => {
                if dsp.frames_written == 0 {
                    return NativeOutcome::FallbackToFfmpeg;
                }
                break;
            }
        };
        let spec = *decoded.spec();
        if spec.rate != SAMPLE_RATE {
            if dsp.frames_written == 0 {
                return NativeOutcome::FallbackToFfmpeg;
            }
            break;
        }
        let ch = spec.channels.count();
        let sb = sample_buf
            .get_or_insert_with(|| SampleBuffer::<f32>::new(decoded.capacity() as u64, spec));
        sb.copy_interleaved_ref(decoded);
        let samples = sb.samples();
        let slice = if ch == 2 {
            samples
        } else if ch == 1 {
            stereo_buf.clear();
            for &s in samples {
                stereo_buf.push(s);
                stereo_buf.push(s);
            }
            &stereo_buf[..]
        } else if ch > 2 {
            stereo_buf.clear();
            for frame in samples.chunks_exact(ch) {
                stereo_buf.push(frame[0]);
                stereo_buf.push(frame[1]);
            }
            &stereo_buf[..]
        } else {
            continue;
        };

        match dsp.write_interleaved_stereo(stream, slice) {
            Ok(true) => {}
            Ok(false) => return NativeOutcome::Superseded,
            Err(msg) => {
                return NativeOutcome::FatalError {
                    message: msg,
                    had_audio: dsp.frames_written > 0,
                };
            }
        }
    }

    if dsp.frames_written > 0 {
        NativeOutcome::Finished
    } else {
        NativeOutcome::FallbackToFfmpeg
    }
}

#[allow(clippy::too_many_arguments)]
fn run_ffmpeg_playback(
    my_gen: u64,
    source: &str,
    is_local: bool,
    start_secs: f64,
    user_agent: Option<&str>,
    stream: &PulseStream<'_>,
    generation: &Arc<AtomicU64>,
    paused: &Arc<AtomicBool>,
    muted: &Arc<AtomicBool>,
    volume_bits: &Arc<AtomicU32>,
    loudness_gain_bits: &Arc<AtomicU32>,
    eq_enabled: &Arc<AtomicBool>,
    eq_bands: &Arc<[AtomicU32; 10]>,
    position_bits: &Arc<AtomicU64>,
    active_child: &Arc<Mutex<Option<Child>>>,
    event_tx: &Sender<AudioEvent>,
) {
    let mut cmd = Command::new("ffmpeg");
    cmd.args([
        "-nostdin",
        "-hide_banner",
        "-loglevel",
        "error",
        "-probesize",
        "32768",
        "-analyzeduration",
        "0",
    ]);
    if !is_local {
        cmd.args([
            "-reconnect",
            "1",
            "-reconnect_streamed",
            "1",
            "-reconnect_delay_max",
            "5",
        ]);
        if let Some(ua) = user_agent {
            cmd.args(["-user_agent", ua]);
        }
    }
    if start_secs > 0.25 {
        cmd.args(["-ss", &format!("{start_secs:.2}")]);
    }
    cmd.args([
        "-i",
        source,
        "-vn",
        "-f",
        "f32le",
        "-acodec",
        "pcm_f32le",
        "-ar",
        &SAMPLE_RATE.to_string(),
        "-ac",
        &CHANNELS.to_string(),
        "pipe:1",
    ]);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            let _ = event_tx.send(AudioEvent::Error {
                generation: my_gen,
                message: format!("Failed to start ffmpeg: {e}"),
                had_audio: false,
            });
            return;
        }
    };

    let mut stdout = match child.stdout.take() {
        Some(s) => s,
        None => return,
    };
    let mut stderr_pipe = child.stderr.take();

    {
        if generation.load(Ordering::SeqCst) != my_gen {
            let _ = child.kill();
            let _ = child.wait();
            return;
        }
        if let Ok(mut guard) = active_child.lock() {
            if let Some(mut old) = guard.replace(child) {
                let _ = old.kill();
                thread::spawn(move || {
                    let _ = old.wait();
                });
            }
        }
    }

    let mut buf = vec![0u8; CHUNK_BYTES];
    let mut float_buf = vec![0.0_f32; CHUNK_FRAMES * 2];
    let mut dsp = DspContext::new(
        my_gen,
        start_secs,
        generation,
        paused,
        muted,
        volume_bits,
        loudness_gain_bits,
        eq_enabled,
        eq_bands,
        position_bits,
    );

    loop {
        if !dsp.wait_if_paused(stream) {
            return;
        }

        let n = match read_exact_or_eof(&mut stdout, &mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(_) => break,
        };

        let aligned = n - (n % BYTES_PER_FRAME);
        if aligned == 0 {
            continue;
        }
        let n_floats = aligned / 4;
        for (i, &b) in buf[..aligned].as_chunks::<4>().0.iter().enumerate() {
            float_buf[i] = f32::from_le_bytes(b);
        }
        match dsp.write_interleaved_stereo(stream, &float_buf[..n_floats]) {
            Ok(true) => {}
            Ok(false) => return,
            Err(msg) => {
                if generation.load(Ordering::SeqCst) == my_gen {
                    let _ = event_tx.send(AudioEvent::Error {
                        generation: my_gen,
                        message: msg,
                        had_audio: dsp.frames_written > 0,
                    });
                }
                return;
            }
        }
    }

    if generation.load(Ordering::SeqCst) == my_gen {
        let mut stderr_buf = Vec::new();
        if let Some(ref mut err_pipe) = stderr_pipe {
            let _ = err_pipe.take(4096).read_to_end(&mut stderr_buf);
        }
        let exit_ok = if let Ok(mut guard) = active_child.lock() {
            if let Some(mut c) = guard.take() {
                c.wait().map(|s| s.success()).unwrap_or(false)
            } else {
                true
            }
        } else {
            true
        };

        if generation.load(Ordering::SeqCst) != my_gen {
            return;
        }

        if dsp.frames_written == 0 || !exit_ok {
            let raw_err = String::from_utf8_lossy(&stderr_buf);
            let msg = sanitize_ffmpeg_error(&raw_err);
            let _ = event_tx.send(AudioEvent::Error {
                generation: my_gen,
                message: msg,
                had_audio: dsp.frames_written > 0,
            });
            return;
        }

        stream.drain();
        if generation.load(Ordering::SeqCst) == my_gen {
            let _ = event_tx.send(AudioEvent::TrackFinished { generation: my_gen });
        }
    }
}

/// Smoke-test / benchmark helper: opens a remote URL or local file via the native
/// `symphonia + libopus` pipeline and returns `(decoded_frames, elapsed_ms)`.
pub fn verify_native_decode_url(url: &str) -> Result<(usize, u128), String> {
    let t0 = std::time::Instant::now();
    let olib = OpusLib::load().ok_or_else(|| "libopus.so.0 not found".to_string())?;
    let http = Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .build()
        .map_err(|e| e.to_string())?;
    let resp = http
        .get(url)
        .header(
            "User-Agent",
            "Mozilla/5.0 (X11; Linux x86_64; rv:136.0) Gecko/20100101 Firefox/136.0",
        )
        .send()
        .map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status()));
    }
    let mut hint = Hint::new();
    hint.with_extension("webm");
    let mss = MediaSourceStream::new(
        Box::new(ReadOnlySource::new(resp)),
        MediaSourceStreamOptions::default(),
    );
    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|e| format!("symphonia probe error: {e}"))?;
    let mut format = probed.format;
    let track = format
        .tracks()
        .iter()
        .find(|t| t.codec_params.codec == CODEC_TYPE_OPUS)
        .cloned()
        .ok_or_else(|| "Opus track not found".to_string())?;
    let mut dec = olib
        .create_decoder(SAMPLE_RATE as i32, 2)
        .ok_or_else(|| "Failed to initialize Opus decoder".to_string())?;
    let mut pcm = vec![0.0_f32; OPUS_MAX_FRAME_SAMPLES * 2];
    for _ in 0..8 {
        let pkt = format
            .next_packet()
            .map_err(|e| format!("packet read error: {e}"))?;
        if pkt.track_id() == track.id && !pkt.data.is_empty() {
            let n = dec
                .decode_f32(&pkt.data, &mut pcm)
                .map_err(|c| format!("opus decode error: {c}"))?;
            if n > 0 {
                return Ok((n, t0.elapsed().as_millis()));
            }
        }
    }
    Err("No Opus frames produced".into())
}

fn sanitize_ffmpeg_error(stderr: &str) -> String {
    let first_useful = stderr
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.starts_with("Error opening input file http"));
    match first_useful {
        Some(line) => {
            if line.contains("403 Forbidden") {
                "Audio stream rejected (HTTP 403 Forbidden)".into()
            } else if line.contains("404 Not Found") {
                "Audio stream not found (HTTP 404)".into()
            } else if let Some(idx) = line.find("https://") {
                format!("Audio stream error: {}", line[..idx].trim())
            } else {
                let short: String = line.chars().take(140).collect();
                format!("Audio stream error: {short}")
            }
        }
        None => "Failed to open audio stream (empty data)".into(),
    }
}

#[inline]
fn soft_clip(x: f32) -> f32 {
    if x.abs() <= 0.92 {
        x
    } else {
        x.signum() * (0.92 + 0.08 * ((x.abs() - 0.92) / 0.08).tanh())
    }
}

fn read_exact_or_eof<R: Read>(reader: &mut R, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut total = 0;
    while total < buf.len() {
        match reader.read(&mut buf[total..]) {
            Ok(0) => break,
            Ok(n) => total += n,
            Err(ref e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(total)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_eq_flat_passthrough_and_boost_stability() {
        let mut eq = StereoEqBank::new();
        eq.update_if_needed([0.0; 10]);
        for i in 0..64 {
            let s = (i as f32 * 0.1).sin() * 0.5;
            let (l, r) = eq.process_stereo(s, -s);
            assert!((l - s).abs() < 1e-5);
            assert!((r + s).abs() < 1e-5);
        }

        // Apply +6 dB bass boost and verify finite bounded output
        eq.update_if_needed([6.0, 4.0, 2.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
        for i in 0..256 {
            let s =
                (2.0 * std::f32::consts::PI * 64.0 * (i as f32) / SAMPLE_RATE as f32).sin() * 0.4;
            let (l, r) = eq.process_stereo(s, s);
            assert!(l.is_finite() && r.is_finite());
            assert!(soft_clip(l).abs() <= 1.0);
        }
    }

    #[test]
    fn test_sanitize_ffmpeg_error_strips_url_noise() {
        let err = "[in#0 @ 0x55a] Error opening input: Server returned 403 Forbidden (access denied)\nError opening input file https://rr4---sn.googlevideo.com/videoplayback?sig=secret";
        assert_eq!(
            sanitize_ffmpeg_error(err),
            "Audio stream rejected (HTTP 403 Forbidden)"
        );
        assert_eq!(
            sanitize_ffmpeg_error(""),
            "Failed to open audio stream (empty data)"
        );
    }

    #[test]
    fn test_opus_lib_loads_and_decodes_on_host() {
        let lib = OpusLib::load().expect("libopus.so.0 should be available on Fedora");
        let _dec = lib
            .create_decoder(SAMPLE_RATE as i32, 2)
            .expect("opus decoder should initialize at 48kHz stereo");
    }

    #[test]
    fn test_resumable_http_reader_recovers_mid_body_drop() {
        use std::io::{BufRead, BufReader};
        use std::net::TcpListener;

        let payload: Vec<u8> = (0..32_768u32).map(|i| (i % 251) as u8).collect();
        let split_at = 10_000usize;
        let payload_srv = payload.clone();

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind local test server");
        let addr = listener.local_addr().unwrap();

        let server = thread::spawn(move || {
            // Request 1: declare full Content-Length, send only `split_at` bytes, then drop socket!
            if let Ok((mut sock, _)) = listener.accept() {
                let mut br = BufReader::new(sock.try_clone().unwrap());
                let mut line = String::new();
                while br.read_line(&mut line).unwrap_or(0) > 0 {
                    if line == "\r\n" || line == "\n" {
                        break;
                    }
                    line.clear();
                }
                let hdr = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    payload_srv.len()
                );
                let _ = sock.write_all(hdr.as_bytes());
                let _ = sock.write_all(&payload_srv[..split_at]);
                let _ = sock.flush();
                drop(sock); // abrupt mid-body drop!
            }

            // Request 2: must carry `Range: bytes=10000-`, reply 206 Partial Content with remainder
            if let Ok((mut sock, _)) = listener.accept() {
                let mut br = BufReader::new(sock.try_clone().unwrap());
                let mut req_headers = String::new();
                let mut line = String::new();
                while br.read_line(&mut line).unwrap_or(0) > 0 {
                    if line == "\r\n" || line == "\n" {
                        break;
                    }
                    req_headers.push_str(&line);
                    line.clear();
                }
                let start_offset = req_headers
                    .lines()
                    .find_map(|l| {
                        let lower = l.to_ascii_lowercase();
                        let rest = lower.strip_prefix("range: bytes=")?;
                        rest.split('-').next()?.trim().parse::<usize>().ok()
                    })
                    .unwrap_or(0);
                let rem = &payload_srv[start_offset..];
                let hdr = format!(
                    "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {}-{}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    start_offset,
                    payload_srv.len() - 1,
                    payload_srv.len(),
                    rem.len()
                );
                let _ = sock.write_all(hdr.as_bytes());
                let _ = sock.write_all(rem);
                let _ = sock.flush();
            }
        });

        let http = Client::builder().build().unwrap();
        let url = format!("http://{addr}/stream.webm");
        let resp = http.get(&url).send().expect("initial GET");
        let gen = Arc::new(AtomicU64::new(1));
        let mut reader = ResumableHttpReader::new(http, url, "TestUA/1.0".into(), resp, gen, 1);

        let mut got = Vec::new();
        reader.read_to_end(&mut got).expect("resumed read completes");
        server.join().unwrap();
        assert_eq!(got.len(), payload.len());
        assert_eq!(got, payload);
    }

    #[test]
    fn test_anti_click_ramp_smooths_edges() {
        // Silent frame skips fade-out allocation
        assert!(build_fade_out_tail((0.0, 0.0), FADE_OUT_FRAMES).is_empty());

        // Non-zero frame decays monotonically to exact 0.0
        let tail = build_fade_out_tail((0.5, -0.5), 100);
        assert_eq!(tail.len(), 100 * BYTES_PER_FRAME);
        let first_l = f32::from_le_bytes(tail[0..4].try_into().unwrap());
        let last_l = f32::from_le_bytes(tail[tail.len() - 8..tail.len() - 4].try_into().unwrap());
        let last_r = f32::from_le_bytes(tail[tail.len() - 4..].try_into().unwrap());
        assert!(first_l > 0.45 && first_l < 0.5);
        assert!(last_l.abs() < 1e-6);
        assert!(last_r.abs() < 1e-6);

        // Gain slew steps smoothly toward target without snapping
        let g1 = slew_gain(0.0, 1.0, GAIN_RAMP_STEP);
        assert!((g1 - GAIN_RAMP_STEP).abs() < 1e-6);
        let mut g = 0.0;
        for _ in 0..1000 {
            g = slew_gain(g, 1.0, GAIN_RAMP_STEP);
        }
        assert!((g - 1.0).abs() < 1e-6);
    }

    #[test]
    fn test_native_symphonia_libopus_decodes_ogg_opus_fixture() {
        let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/sine-1s.ogg");
        let file = std::fs::File::open(&fixture).expect("synthetic Ogg-Opus fixture should exist");
        let olib = OpusLib::load().expect("libopus.so.0 should be available");

        let mut hint = Hint::new();
        hint.with_extension("ogg");
        let mss = MediaSourceStream::new(Box::new(file), MediaSourceStreamOptions::default());
        let probed = symphonia::default::get_probe()
            .format(
                &hint,
                mss,
                &FormatOptions::default(),
                &MetadataOptions::default(),
            )
            .expect("symphonia should probe synthetic Ogg-Opus fixture");

        let mut format = probed.format;
        let track = format
            .tracks()
            .iter()
            .find(|t| t.codec_params.codec == CODEC_TYPE_OPUS)
            .cloned()
            .expect("Opus track should be detected");

        let mut dec = olib
            .create_decoder(SAMPLE_RATE as i32, 2)
            .expect("Opus decoder should initialize");
        let mut pcm = vec![0.0_f32; OPUS_MAX_FRAME_SAMPLES * 2];
        let mut total_frames = 0usize;
        let mut peak = 0.0_f32;

        while let Ok(pkt) = format.next_packet() {
            if pkt.track_id() != track.id || pkt.data.is_empty() {
                continue;
            }
            let n = dec
                .decode_f32(&pkt.data, &mut pcm)
                .expect("Opus packet should decode cleanly");
            total_frames += n;
            for &s in &pcm[..n * 2] {
                assert!(s.is_finite());
                peak = peak.max(s.abs());
            }
        }

        // 1 second at 48kHz stereo should yield ~48,000 frames with non-silent 440Hz tone
        assert!(
            total_frames >= 40_000,
            "expected >=40k decoded frames, got {total_frames}"
        );
        assert!(peak > 0.05, "expected audible sine wave peak, got {peak}");
    }
}
