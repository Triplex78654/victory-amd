//! The console's audio DSP (`chad.dll`): streams that convolve blocks of
//! float samples with an impulse response (reverb), or run other block
//! transforms, on a coprocessor.
//!
//! A title connects once with a memory block for the DSP, activates
//! streams, and submits one command per block (gains, an input and an
//! output buffer). Activation hands back a status block whose second word is
//! the ticket of the last completed command and whose fourth is its result;
//! the title checks it one block later and treats a late command as an
//! overrun. A thread of the connection's own runs the commands in their
//! order, as the console's coprocessor runs beside the title ([`async_on`]).
//!
//! Convolution runs on the host with the console's partitioned
//! frequency-domain impulse responses (see [`super::dsp_convolve`]), so
//! reverb returns are wet. The FFT and IFFT stream transforms remain silent:
//! their inputs and outputs are spectra, not audio a title can play.
#![allow(non_snake_case)]
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::collections::VecDeque;
use std::ffi::c_void;
use std::sync::atomic::{Ordering, fence};
use std::sync::{Arc, Condvar, Mutex};

use super::dsp_convolve::Convolver;

use super::xasync::E_INVALIDARG;
use super::xgameruntime::{HRESULT, S_OK};
use crate::{HleModule, hle_export};

const E_POINTER: HRESULT = 0x8000_4003_u32 as i32;
const E_OUTOFMEMORY: HRESULT = 0x8007_000E_u32 as i32;

const CONVOLUTION: u32 = 1;
/// XDspActivationOptions: a per-channel IR and deinterleaved blocks both
/// need a stereo stream; polar format is for FFT/IFFT only.
const DEINTERLEAVED: u32 = 2;
const STEREO_IR: u32 = 8;
const STEREO_OPTIONS: u32 = STEREO_IR | DEINTERLEAVED;
const NOT_FOR_CONVOLUTION: u32 = 4;

pub struct Dsp {
    max_streams: u32,
    active: Mutex<u32>,
    shared: Arc<Shared>,
    /// The thread that runs the commands ([`async_on`]).
    worker: Option<std::thread::JoinHandle<()>>,
}

/// What the title's calls and the connection's thread share.
#[derive(Default)]
struct Shared {
    jobs: Mutex<Jobs>,
    /// A job was queued, or the connection ends.
    wake: Condvar,
    /// A job was done.
    done: Condvar,
}

#[derive(Default)]
struct Jobs {
    pending: VecDeque<Job>,
    /// The stream (its address) whose job runs now; 0: none.
    running: usize,
    stop: bool,
}

#[derive(Clone, Copy)]
struct Job {
    stream: usize,
    command: Command,
    ticket: u32,
}

// SAFETY: the command's buffers stay the title's until the ticket completes,
// as on the console; the stream lives until its jobs are done (`XDspDeactivate`).
unsafe impl Send for Job {}

/// Whether commands run on a thread of the connection's own
/// (`VICTORY_DSP_ASYNC=0`: on the title's thread when submitted, as before).
/// On the hottest title thread of a street scene they took ~13% of its time.
fn async_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_DSP_ASYNC").is_none_or(|v| v != "0"))
}

fn lock(shared: &Shared) -> std::sync::MutexGuard<'_, Jobs> {
    shared.jobs.lock().unwrap_or_else(|e| e.into_inner())
}

/// Runs the jobs in their order until the connection ends.
fn work(shared: &Shared) {
    let mut jobs = lock(shared);
    loop {
        while jobs.pending.is_empty() && !jobs.stop {
            jobs = shared.wake.wait(jobs).unwrap_or_else(|e| e.into_inner());
        }
        let Some(job) = jobs.pending.pop_front() else { return };
        jobs.running = job.stream;
        drop(jobs);
        // SAFETY: `XDspDeactivate` waits for the stream's jobs before freeing it.
        complete(unsafe { &*(job.stream as *const Stream) }, &job.command, job.ticket);
        jobs = lock(shared);
        jobs.running = 0;
        shared.done.notify_all();
    }
}

/// What activation describes.
#[repr(C, packed)]
pub struct StreamDesc {
    kind: u32,
    options: u32,
    frames: u32,
    channels: u32,
    ir_floats: u32,
    ir: *const f32,
}

/// The status block a stream's owner polls.
#[repr(C)]
pub struct Status {
    submitted: u32,
    completed: u32,
    reserved: u32,
    result: HRESULT,
}

pub struct Stream {
    dsp: *mut Dsp,
    frames: u32,
    channels: u32,
    /// Ours (from a `Box`), freed by `XDspDeactivate`; the title reads it.
    status: *mut Status,
    /// `None` for the FFT/IFFT transforms, which we do not compute. Only
    /// the thread that runs the stream's commands locks it.
    convolver: Mutex<Option<Convolver>>,
    deinterleaved: bool,
}

/// One block of work.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Command {
    gains: [f32; 2],
    input: *const f32,
    output: *mut f32,
    reserved: u64,
}

pub extern "system" fn XDspConnectWithMaximumStreamLimit(
    base: *mut c_void,
    base_length: u32,
    ir_seconds: u32,
    max_streams: u32,
    max_channels: u32,
    out: *mut *mut Dsp,
) -> HRESULT {
    if base.is_null()
        || !(0x1_0000..=0x1F40_0000).contains(&base_length)
        || ir_seconds > 0x80
        || max_streams > 0x100
        || max_channels > 2
    {
        return E_INVALIDARG;
    }
    if out.is_null() {
        return E_POINTER;
    }
    tracing::info!(
        base_length,
        ir_seconds,
        max_streams,
        max_channels,
        "audio DSP connected"
    );
    let shared = Arc::new(Shared::default());
    let worker = async_on().then(|| {
        let shared = shared.clone();
        std::thread::Builder::new()
            .name("victory-dsp".into())
            .spawn(move || work(&shared))
            .expect("the audio DSP's thread starts")
    });
    let dsp = Box::new(Dsp {
        max_streams,
        active: Mutex::new(0),
        shared,
        worker,
    });
    // SAFETY: checked non-null.
    unsafe { out.write(Box::into_raw(dsp)) };
    S_OK
}

pub extern "system" fn XDspDisconnect(dsp: *mut Dsp) -> HRESULT {
    if dsp.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: made by `XDspConnectWithMaximumStreamLimit`; disconnected
    // once, after its streams.
    let mut dsp = unsafe { Box::from_raw(dsp) };
    lock(&dsp.shared).stop = true;
    dsp.shared.wake.notify_all();
    if let Some(worker) = dsp.worker.take() {
        let _ = worker.join();
    }
    S_OK
}

/// The longest impulse response read from title memory, in floats.
const MAX_IR_FLOATS: u32 = 0x80 * 48_000 * 2;

fn valid(desc: &StreamDesc) -> bool {
    let (kind, options, frames, channels) = (desc.kind, desc.options, desc.frames, desc.channels);
    let shape = if kind == CONVOLUTION {
        (1..=2).contains(&channels)
            && matches!(frames, 0x200 | 0x400)
            && options & NOT_FOR_CONVOLUTION == 0
            // The console's IR is complex pairs, one filter block at least.
            && !desc.ir.is_null()
            && desc.ir_floats >= 2 * frames
            // At most the longest IR a connection allows (0x80 s at 48 kHz,
            // complex pairs): the title's length is not trusted further.
            && desc.ir_floats <= MAX_IR_FLOATS
    } else {
        channels == 1 && matches!(frames, 0x200 | 0x400 | 0x800)
    };
    shape && (options & STEREO_OPTIONS == 0 || channels == 2)
}

pub extern "system" fn XDspActivate(
    dsp: *mut Dsp,
    desc: *const StreamDesc,
    status: *mut *const Status,
    stream: *mut *mut Stream,
) -> HRESULT {
    if status.is_null() || stream.is_null() {
        return E_POINTER;
    }
    if dsp.is_null() || desc.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: checked non-null; the title passes its description.
    let desc = unsafe { &*desc };
    if !valid(desc) {
        return E_INVALIDARG;
    }
    let (kind, options, frames, channels) = (desc.kind, desc.options, desc.frames, desc.channels);
    tracing::debug!(
        kind,
        options,
        frames,
        channels,
        "audio DSP stream activated"
    );
    let convolver = if kind == CONVOLUTION {
        // `ir_floats` is one channel's length; a stereo IR holds one per
        // channel (JMAN730/project-flamingo 645abbeb).
        let stereo_ir = options & STEREO_IR != 0;
        let len = desc.ir_floats as usize * if stereo_ir { channels as usize } else { 1 };
        // SAFETY: `valid` checked the pointer; the title's IR holds
        // `ir_floats` floats per IR channel and stays alive in title memory
        // for the stream's lifetime (the console copies it here).
        let ir = unsafe { std::slice::from_raw_parts(desc.ir, len) };
        match Convolver::new(
            ir,
            desc.ir_floats as usize,
            frames as usize,
            channels as usize,
            stereo_ir,
        ) {
            Some(convolver) => Some(convolver),
            None => {
                tracing::warn!(ir_floats = { desc.ir_floats }, frames, channels, options, "audio DSP convolution stream refused");
                return E_INVALIDARG;
            }
        }
    } else {
        None
    };
    // Reserve the stream only once it can be made, so a refused activation
    // does not hold a slot.
    {
        // SAFETY: a connection from `XDspConnectWithMaximumStreamLimit`.
        let dsp = unsafe { &*dsp };
        let mut active = dsp.active.lock().unwrap_or_else(|e| e.into_inner());
        if *active >= dsp.max_streams {
            return E_OUTOFMEMORY;
        }
        *active += 1;
    }
    let new = Box::new(Stream {
        dsp,
        frames: desc.frames,
        channels: desc.channels,
        status: Box::into_raw(Box::new(Status {
            submitted: 0,
            completed: 0,
            reserved: 0,
            result: S_OK,
        })),
        convolver: Mutex::new(convolver),
        deinterleaved: options & DEINTERLEAVED != 0,
    });
    // SAFETY: checked non-null.
    unsafe {
        status.write(new.status);
        stream.write(Box::into_raw(new));
    }
    S_OK
}

pub extern "system" fn XDspDeactivate(stream: *mut Stream) -> HRESULT {
    if stream.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: made by `XDspActivate`; deactivated once.
    let stream = unsafe { Box::from_raw(stream) };
    // SAFETY: the connection outlives its streams.
    let dsp = unsafe { &*stream.dsp };
    // The connection's thread may still have the stream's commands to run.
    let address = &raw const *stream as usize;
    let mut jobs = lock(&dsp.shared);
    while jobs.running == address || jobs.pending.iter().any(|j| j.stream == address) {
        jobs = dsp.shared.done.wait(jobs).unwrap_or_else(|e| e.into_inner());
    }
    drop(jobs);
    // SAFETY: made by `XDspActivate` with `Box::into_raw`; no job uses it now.
    drop(unsafe { Box::from_raw(stream.status) });
    *dsp.active.lock().unwrap_or_else(|e| e.into_inner()) -= 1;
    S_OK
}

/// Queues the command to the connection's thread, or runs it at once
/// ([`async_on`]). Convolution writes wet output; the FFT and IFFT
/// transforms still return silence.
pub extern "system" fn XDspSubmitCommand(
    stream: *mut Stream,
    command: *const Command,
    ticket: *mut u32,
) -> HRESULT {
    if stream.is_null() || command.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: a stream from `XDspActivate`, the title's command.
    let (stream, command) = unsafe { (&*stream, command.read_unaligned()) };
    // SAFETY: the stream's status block; only the submitting title thread
    // writes `submitted`.
    let next = unsafe {
        let submitted = &raw mut (*stream.status).submitted;
        let next = submitted.read_volatile().wrapping_add(1);
        submitted.write_volatile(next);
        next
    };
    if !ticket.is_null() {
        // SAFETY: optional out parameter.
        unsafe { ticket.write(next) };
    }
    // SAFETY: the connection outlives its streams.
    let dsp = unsafe { &*stream.dsp };
    if dsp.worker.is_some() {
        lock(&dsp.shared).pending.push_back(Job {
            stream: &raw const *stream as usize,
            command,
            ticket: next,
        });
        dsp.shared.wake.notify_one();
    } else {
        complete(stream, &command, next);
    }
    S_OK
}

/// Runs one command and marks its ticket completed.
fn complete(stream: &Stream, command: &Command, ticket: u32) {
    if !command.output.is_null() {
        let samples = (stream.frames * stream.channels) as usize;
        let mut written = false;
        let mut convolver = stream.convolver.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(convolver) = convolver.as_mut()
            && !command.input.is_null()
        {
            // SAFETY: the title's input and output buffers hold one block.
            let (input, output) = unsafe {
                (
                    std::slice::from_raw_parts(command.input, samples),
                    std::slice::from_raw_parts_mut(command.output, samples),
                )
            };
            written = convolver.process(
                input,
                output,
                command.gains,
                stream.deinterleaved,
                stream.deinterleaved,
            );
            if written {
                // shortcut: an IR in a layout not seen yet must not blast the
                // mix (one NaN in it makes every sample infinite). NaN and
                // infinity become silence, the rest is held to [-1, 1].
                for s in output.iter_mut() {
                    *s = if s.is_finite() { s.clamp(-1.0, 1.0) } else { 0.0 };
                }
            }
        }
        if !written {
            // SAFETY: the title's output buffer holds one block.
            unsafe { std::ptr::write_bytes(command.output, 0, samples) };
        }
    }
    // The output is written before the title can see the ticket completed.
    fence(Ordering::Release);
    // SAFETY: the status block is read by title code on other threads.
    unsafe {
        (&raw mut (*stream.status).result).write_volatile(S_OK);
        (&raw mut (*stream.status).completed).write_volatile(ticket);
    }
}

pub(crate) fn module() -> HleModule {
    HleModule {
        name: "dsp",
        dlls: &["chad.dll"],
        exports: vec![
            hle_export!(XDspConnectWithMaximumStreamLimit),
            hle_export!(XDspDisconnect),
            hle_export!(XDspActivate),
            hle_export!(XDspDeactivate),
            hle_export!(XDspSubmitCommand),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Until the stream's thread has completed `ticket`.
    fn settle(status: *const Status, ticket: u32) {
        // SAFETY: a live stream's status block.
        while unsafe { (&raw const (*status).completed).read_volatile() } != ticket {
            std::thread::yield_now();
        }
    }

    #[test]
    fn convolution_stream_as_the_title_drives_it() {
        let mut base = vec![0u8; 0x10_0000];
        let mut dsp = std::ptr::null_mut();
        assert_eq!(
            XDspConnectWithMaximumStreamLimit(
                base.as_mut_ptr().cast(),
                0x10_0000,
                24,
                0x80,
                1,
                &mut dsp
            ),
            S_OK
        );
        let ir = vec![0f32; 0x800];
        // Stereo convolution with option 2, as the title asks for.
        let desc = StreamDesc {
            kind: CONVOLUTION,
            options: 2,
            frames: 0x400,
            channels: 2,
            ir_floats: 0x800,
            ir: ir.as_ptr(),
        };
        let (mut status, mut stream) = (std::ptr::null(), std::ptr::null_mut());
        assert_eq!(XDspActivate(dsp, &desc, &mut status, &mut stream), S_OK);
        let mut output = vec![1f32; 0x800];
        let input = vec![0.5f32; 0x800];
        let command = Command {
            gains: [1.0, 1.0],
            input: input.as_ptr(),
            output: output.as_mut_ptr(),
            reserved: 0,
        };
        let mut ticket = 0;
        assert_eq!(XDspSubmitCommand(stream, &command, &mut ticket), S_OK);
        settle(status, ticket);
        // SAFETY: the stream's status block.
        let (completed, result) = unsafe { ((*status).completed, (*status).result) };
        assert_eq!((completed, result), (ticket, S_OK));
        assert!(output.iter().all(|&s| s == 0.0));
        assert_eq!(XDspDeactivate(stream), S_OK);

        // Mono streams refuse stereo options; transforms are mono only.
        let bad = StreamDesc {
            channels: 1,
            ..desc
        };
        assert_eq!(
            XDspActivate(dsp, &bad, &mut status, &mut stream),
            E_INVALIDARG
        );
        let transform = StreamDesc {
            kind: 2,
            options: 0,
            channels: 1,
            ir_floats: 0,
            ir: std::ptr::null(),
            ..desc
        };
        assert_eq!(
            XDspActivate(dsp, &transform, &mut status, &mut stream),
            S_OK
        );
        assert_eq!(XDspDeactivate(stream), S_OK);
        assert_eq!(XDspDisconnect(dsp), S_OK);
    }

    #[test]
    fn convolution_through_the_api_returns_wet_audio() {
        const BLOCK: usize = 0x200;
        let mut base = vec![0u8; 0x10_0000];
        let mut dsp = std::ptr::null_mut();
        assert_eq!(
            XDspConnectWithMaximumStreamLimit(
                base.as_mut_ptr().cast(),
                0x10_0000,
                24,
                4,
                2,
                &mut dsp
            ),
            S_OK
        );
        // A unity impulse in the console's frequency-domain layout.
        let mut time = vec![0f32; BLOCK];
        time[0] = 1.0;
        let ir = crate::modules::dsp_convolve::encode_ir(&time, BLOCK);
        let desc = StreamDesc {
            kind: CONVOLUTION,
            options: 0,
            frames: BLOCK as u32,
            channels: 1,
            ir_floats: ir.len() as u32,
            ir: ir.as_ptr(),
        };
        let (mut status, mut stream) = (std::ptr::null(), std::ptr::null_mut());
        assert_eq!(XDspActivate(dsp, &desc, &mut status, &mut stream), S_OK);
        let input = vec![0.75f32; BLOCK];
        let mut output = vec![0f32; BLOCK];
        let command = Command {
            gains: [1.0, 1.0],
            input: input.as_ptr(),
            output: output.as_mut_ptr(),
            reserved: 0,
        };
        let mut ticket = 0;
        assert_eq!(XDspSubmitCommand(stream, &command, &mut ticket), S_OK);
        settle(status, ticket);
        assert_eq!(ticket, 1);
        // SAFETY: the stream's status block.
        let (completed, result) = unsafe { ((*status).completed, (*status).result) };
        assert_eq!((completed, result), (ticket, S_OK));
        let energy: f32 = output.iter().map(|s| s * s).sum::<f32>() / BLOCK as f32;
        assert!(energy > 0.5, "wet return, energy {energy}");
        assert_eq!(XDspDeactivate(stream), S_OK);
        assert_eq!(XDspDisconnect(dsp), S_OK);
    }
}
