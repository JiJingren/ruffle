//! Audio output via AudioQueue (AudioToolbox) + ruffle's built-in AudioMixer.
//!
//! The mixer decodes registered SWF sounds (PCM/ADPCM/MP3/...) and resamples
//! to the output rate; the AudioQueue callback thread pulls interleaved
//! stereo i16 frames from an AudioMixerProxy.

use std::ffi::c_void;
use std::ptr;
use std::sync::atomic::{AtomicUsize, Ordering};

use ruffle_core::backend::audio::{
    AudioBackend, AudioMixer, DecodeError, RegisterError, SoundHandle, SoundInstanceHandle,
    SoundStreamInfo, SoundTransform, swf,
};
use ruffle_core::impl_audio_mixer_backend;

use crate::log::log_line;

const SAMPLE_RATE: u32 = 44100;
const CHANNELS: u32 = 2;
const BYTES_PER_FRAME: u32 = CHANNELS * 2; // stereo i16
const BUF_FRAMES: u32 = 2048;
const NUM_BUFS: u32 = 4;

/// The live AudioQueue (0 until `IosAudioBackend::new` succeeds). Used by the
/// app lifecycle handlers to pause/resume audio around backgrounding.
static AUDIO_QUEUE: AtomicUsize = AtomicUsize::new(0);

/// Release audio for background suspension. On iOS 6 an active AudioQueue
/// keeps a preventSuspend assertion, and without UIBackgroundModes the app is
/// killed for holding it, so pause the queue and deactivate the session.
pub fn suspend() {
    unsafe {
        let aq = AUDIO_QUEUE.load(Ordering::SeqCst) as AudioQueueRef;
        if !aq.is_null() {
            AudioQueuePause(aq);
        }
        let st = AudioSessionSetActive(0);
        log_line(&format!("## audio suspend st={st}"));
    }
}

/// Reactivate the audio session and restart the queue after foregrounding.
pub fn resume() {
    unsafe {
        let st = AudioSessionSetActive(1);
        log_line(&format!("## audio resume st={st}"));
        let aq = AUDIO_QUEUE.load(Ordering::SeqCst) as AudioQueueRef;
        if !aq.is_null() {
            let st = AudioQueueStart(aq, ptr::null());
            log_line(&format!("## audio restart st={st}"));
        }
    }
}

#[repr(C)]
struct ASBD {
    sample_rate: f64,
    format_id: u32,
    format_flags: u32,
    bytes_per_packet: u32,
    frames_per_packet: u32,
    bytes_per_frame: u32,
    channels_per_frame: u32,
    bits_per_channel: u32,
    reserved: u32,
}

#[repr(C)]
struct AQB {
    audio_data_bytes_capacity: u32,
    audio_data: *mut c_void,
    audio_data_byte_size: u32,
    user_data: *mut c_void,
}

type AudioQueueRef = *mut c_void;
type AudioQueueCb = extern "C" fn(*mut c_void, AudioQueueRef, *mut AQB);

#[link(name = "AudioToolbox", kind = "framework")]
extern "C" {
    fn AudioQueueNewOutput(
        desc: *const ASBD,
        callback: AudioQueueCb,
        user_data: *mut c_void,
        run_loop: *mut c_void,
        run_loop_mode: *const c_void,
        flags: u32,
        out_aq: *mut AudioQueueRef,
    ) -> i32;
    fn AudioQueueAllocateBuffer(aq: AudioQueueRef, byte_size: u32, out_buf: *mut *mut AQB)
        -> i32;
    fn AudioQueueEnqueueBuffer(
        aq: AudioQueueRef,
        buf: *mut AQB,
        num_packet_descs: u32,
        packet_descs: *const c_void,
    ) -> i32;
    fn AudioQueueStart(aq: AudioQueueRef, start_time: *const c_void) -> i32;
    fn AudioQueuePause(aq: AudioQueueRef) -> i32;
    // iOS 6 AudioSession C API (inside AudioToolbox); required before
    // AudioQueueNewOutput on iOS 6, else it dereferences a NULL session.
    fn AudioSessionSetActive(active: u32) -> i32;
    fn AudioSessionInitialize(
        run_loop: *const c_void,
        run_loop_mode: *const c_void,
        interruption_listener: *const c_void,
        client_data: *const c_void,
    ) -> i32;
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFRunLoopGetCurrent() -> *mut c_void;
    static kCFRunLoopDefaultMode: *const c_void;
}

// Kept to retain the -framework AVFoundation link (used by future session
// code); reading the data symbol itself is safe (weakly bound if missing).
#[link(name = "AVFoundation", kind = "framework")]
extern "C" {
    #[allow(dead_code)]
    static AVAudioSessionCategoryPlayback: *mut std::ffi::c_void;
}

extern "C" fn audio_cb(ud: *mut c_void, aq: AudioQueueRef, buf: *mut AQB) {
    unsafe {
        if ud.is_null() || buf.is_null() {
            return;
        }
        let proxy = &mut *(ud as *mut ruffle_core::backend::audio::AudioMixerProxy);
        let frames = (*buf).audio_data_bytes_capacity / BYTES_PER_FRAME;
        if !(*buf).audio_data.is_null() && frames > 0 {
            let samples =
                std::slice::from_raw_parts_mut((*buf).audio_data as *mut i16, (frames * 2) as usize);
            proxy.mix::<i16>(samples);
            (*buf).audio_data_byte_size = frames * BYTES_PER_FRAME;
        }
        AudioQueueEnqueueBuffer(aq, buf, 0, ptr::null());
    }
}

pub struct IosAudioBackend {
    mixer: AudioMixer,
    aq: AudioQueueRef,
    // Leaked on purpose: owned by the AudioQueue callback for the app lifetime.
    proxy: *mut ruffle_core::backend::audio::AudioMixerProxy,
}

impl IosAudioBackend {
    pub fn new() -> Result<Self, String> {
        unsafe {
            log_line("## audio: enter");
            // AVAudioSession setCategory: ObjC calls aborted the app on device
            // (uncatchable ObjC exception). Keep the default ambient session
            // for now; AudioQueue is still audible without the silent switch.
            let desc = ASBD {
                sample_rate: SAMPLE_RATE as f64,
                format_id: u32::from_be_bytes(*b"lpcm"),
                // signed integer | packed, native (little) endian
                format_flags: 0x0C,
                bytes_per_packet: BYTES_PER_FRAME,
                frames_per_packet: 1,
                bytes_per_frame: BYTES_PER_FRAME,
                channels_per_frame: CHANNELS,
                bits_per_channel: 16,
                reserved: 0,
            };

            let mixer = AudioMixer::new(CHANNELS as u8, SAMPLE_RATE);
            log_line("## audio: mixer created");
            let proxy = Box::into_raw(Box::new(mixer.proxy()));

            let st = AudioSessionInitialize(
                ptr::null(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
            );
            log_line(&format!("## audio: AudioSessionInitialize {st}"));

            let mut aq: AudioQueueRef = ptr::null_mut();
            log_line("## audio: aq_new begin");
            let st = AudioQueueNewOutput(
                &desc,
                audio_cb,
                proxy as *mut c_void,
                CFRunLoopGetCurrent(),
                kCFRunLoopDefaultMode,
                0,
                &mut aq,
            );
            log_line(&format!("## audio: aq_new done st={st}"));
            if st != 0 || aq.is_null() {
                return Err(format!("AudioQueueNewOutput failed: {st}"));
            }
            log_line("## audio: queue created");

            for i in 0..NUM_BUFS {
                let mut buf: *mut AQB = ptr::null_mut();
                let st = AudioQueueAllocateBuffer(aq, BUF_FRAMES * BYTES_PER_FRAME, &mut buf);
                if st != 0 || buf.is_null() {
                    return Err(format!("AudioQueueAllocateBuffer[{i}] failed: {st}"));
                }
                // Prime with silence; the callback refills on consumption.
                if !(*buf).audio_data.is_null() {
                    let n = (*buf).audio_data_bytes_capacity as usize;
                    ptr::write_bytes((*buf).audio_data as *mut u8, 0, n);
                    (*buf).audio_data_byte_size = n as u32;
                }
                let st = AudioQueueEnqueueBuffer(aq, buf, 0, ptr::null());
                if st != 0 {
                    return Err(format!("AudioQueueEnqueueBuffer[{i}] failed: {st}"));
                }
            }

            let st = AudioQueueStart(aq, ptr::null());
            if st != 0 {
                return Err(format!("AudioQueueStart failed: {st}"));
            }
            AUDIO_QUEUE.store(aq as usize, Ordering::SeqCst);
            log_line("## audio: AudioQueue started 44100Hz stereo i16");

            Ok(Self {
                mixer,
                aq,
                proxy,
            })
        }
    }
}

impl AudioBackend for IosAudioBackend {
    impl_audio_mixer_backend!(mixer);

    fn play(&mut self) {
        unsafe {
            AudioQueueStart(self.aq, ptr::null());
        }
    }

    fn pause(&mut self) {
        unsafe {
            AudioQueuePause(self.aq);
        }
    }
}
