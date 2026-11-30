//! RTL-SDR radios, through the system's `librtlsdr`.
//!
//! All `unsafe` code for the library is in this module and [`ffi`].

mod ffi;

use std::any::Any;
use std::ffi::{CStr, c_char, c_int, c_uchar, c_void};
use std::ops::ControlFlow;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::ptr::{self, NonNull};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use messages::{DeviceId, DeviceInfo, Frequency, Gain, SampleRate};
use num_complex::Complex32;

use super::{
    BLOCK_SAMPLES, DeviceError, OpenRadio, Radio, SampleSink, SampleStream, StopHandle,
    nearest_gain, samples_from_u8,
};

const ID_PREFIX: &str = "rtlsdr:";
/// USB transfers in flight. With [`BLOCK_SAMPLES`] each, about 0.24 s at 2.048 MS/s.
const BUFFER_COUNT: u32 = 15;
const BUFFER_BYTES: u32 = BLOCK_SAMPLES as u32 * 2;

// libusb error codes that `rtlsdr_open` passes through.
const LIBUSB_ERROR_ACCESS: c_int = -3;
const LIBUSB_ERROR_BUSY: c_int = -6;

/// An open device, closed when the last user drops it.
#[derive(Debug)]
struct Handle {
    dev: NonNull<ffi::Dev>,
    stop: AtomicBool,
}

// SAFETY: the pointer is only passed to `librtlsdr`. The library is used from several threads in
// the same way by its own `rtl_tcp`: one thread blocks in `rtlsdr_read_async` while another changes
// settings or cancels. Settings are changed through `&mut RtlRadio`, so only one thread does that.
unsafe impl Send for Handle {}
// SAFETY: as above.
unsafe impl Sync for Handle {}

impl Handle {
    fn ptr(&self) -> *mut ffi::Dev {
        self.dev.as_ptr()
    }

    fn request_stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        // SAFETY: the device is open for as long as `self` lives. Cancelling when no read is
        // running only returns an error.
        unsafe { ffi::rtlsdr_cancel_async(self.ptr()) };
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: this is the last owner, so no read or setting is in progress.
        unsafe { ffi::rtlsdr_close(self.ptr()) };
    }
}

fn check(operation: &'static str, code: c_int) -> Result<(), DeviceError> {
    if code < 0 {
        Err(DeviceError::Control { operation, code })
    } else {
        Ok(())
    }
}

/// The radios currently attached.
pub(super) fn list() -> Vec<DeviceInfo> {
    // SAFETY: takes no arguments.
    let count = unsafe { ffi::rtlsdr_get_device_count() };
    (0..count)
        .map(|index| DeviceInfo {
            id: DeviceId(format!("{ID_PREFIX}{index}")),
            name: name(index),
        })
        .collect()
}

/// Build a name from the USB strings. `rtlsdr_get_device_name` is the same for most dongles.
fn name(index: u32) -> String {
    let mut strings = [[c_char::default(); 256]; 3];
    let [maker, product, serial] = &mut strings;
    // SAFETY: each buffer holds the 256 bytes the function requires.
    let code = unsafe {
        ffi::rtlsdr_get_device_usb_strings(
            index,
            maker.as_mut_ptr(),
            product.as_mut_ptr(),
            serial.as_mut_ptr(),
        )
    };
    if code != 0 {
        // Typically in use by another program, or no permission to read it.
        return format!("RTL-SDR #{index}");
    }
    let [maker, product, serial] = strings.map(|buffer| {
        // SAFETY: the buffer started zeroed and the library writes a terminated string.
        let text = unsafe { CStr::from_ptr(buffer.as_ptr()) };
        text.to_string_lossy().into_owned()
    });
    format!("{maker} {product} ({serial})")
}

/// Open the radio that [`list`] reported as `id`.
pub(super) fn open(id: &DeviceId) -> Result<OpenRadio, DeviceError> {
    let index: u32 =
        id.0.strip_prefix(ID_PREFIX)
            .and_then(|index| index.parse().ok())
            .ok_or_else(|| DeviceError::NotFound { id: id.0.clone() })?;
    // SAFETY: takes no arguments.
    if index >= unsafe { ffi::rtlsdr_get_device_count() } {
        return Err(DeviceError::NotFound { id: id.0.clone() });
    }
    let mut dev = ptr::null_mut();
    // SAFETY: `dev` is a valid place to store the handle.
    let code = unsafe { ffi::rtlsdr_open(&raw mut dev, index) };
    let dev = match (code, NonNull::new(dev)) {
        (0, Some(dev)) => dev,
        (LIBUSB_ERROR_BUSY, _) => return Err(DeviceError::Busy { id: id.0.clone() }),
        (LIBUSB_ERROR_ACCESS, _) => return Err(DeviceError::AccessDenied { id: id.0.clone() }),
        _ => {
            return Err(DeviceError::Open {
                id: id.0.clone(),
                code,
            });
        },
    };
    let handle = Arc::new(Handle {
        dev,
        stop: AtomicBool::new(false),
    });

    // SAFETY: the device is open; a null pointer asks for the count.
    let count = unsafe { ffi::rtlsdr_get_tuner_gains(handle.ptr(), ptr::null_mut()) };
    let length = usize::try_from(count)
        .ok()
        .filter(|&length| length > 0)
        .ok_or(DeviceError::Control {
            operation: "list gains",
            code: count,
        })?;
    let mut tenths = vec![0; length];
    // SAFETY: `tenths` holds the number of entries the library just reported.
    let written = unsafe { ffi::rtlsdr_get_tuner_gains(handle.ptr(), tenths.as_mut_ptr()) };
    check("list gains", written)?;
    let gains: Vec<Gain> = tenths.into_iter().map(Gain::from_tenths_db).collect();

    let mut radio = RtlRadio {
        handle: Arc::clone(&handle),
        gain: gains[gains.len() / 2],
        gains,
        tuner_agc: false,
    };
    // Put the radio in a known state: manual gain, RTL AGC off.
    radio.set_tuner_agc(false)?;
    radio.set_rtl_agc(false)?;

    Ok(OpenRadio {
        radio: Box::new(radio),
        stream: Box::new(RtlStream { handle }),
    })
}

#[derive(Debug)]
struct RtlRadio {
    handle: Arc<Handle>,
    gains: Vec<Gain>,
    /// The manual gain, applied whenever the tuner AGC is off.
    gain: Gain,
    tuner_agc: bool,
}

impl RtlRadio {
    fn apply_manual_gain(&self) -> Result<(), DeviceError> {
        // SAFETY: the device is open while `handle` lives.
        let code = unsafe { ffi::rtlsdr_set_tuner_gain(self.handle.ptr(), self.gain.tenths_db()) };
        check("set gain", code)
    }
}

impl Radio for RtlRadio {
    fn gains(&self) -> &[Gain] {
        &self.gains
    }

    fn set_center_frequency(&mut self, frequency: Frequency) -> Result<(), DeviceError> {
        let hz = u32::try_from(frequency.hz())
            .map_err(|_| DeviceError::Unsupported("a frequency this high"))?;
        // SAFETY: the device is open while `handle` lives.
        check("set frequency", unsafe {
            ffi::rtlsdr_set_center_freq(self.handle.ptr(), hz)
        })
    }

    fn set_sample_rate(&mut self, rate: SampleRate) -> Result<(), DeviceError> {
        // SAFETY: the device is open while `handle` lives.
        check("set sample rate", unsafe {
            ffi::rtlsdr_set_sample_rate(self.handle.ptr(), rate.hz())
        })
    }

    fn set_gain(&mut self, gain: Gain) -> Result<(), DeviceError> {
        self.gain = nearest_gain(&self.gains, gain).unwrap_or(gain);
        if self.tuner_agc {
            return Ok(());
        }
        self.apply_manual_gain()
    }

    fn set_tuner_agc(&mut self, on: bool) -> Result<(), DeviceError> {
        // SAFETY: the device is open while `handle` lives.
        let code = unsafe { ffi::rtlsdr_set_tuner_gain_mode(self.handle.ptr(), c_int::from(!on)) };
        check("set tuner AGC", code)?;
        self.tuner_agc = on;
        if on {
            return Ok(());
        }
        self.apply_manual_gain()
    }

    fn set_rtl_agc(&mut self, on: bool) -> Result<(), DeviceError> {
        // SAFETY: the device is open while `handle` lives.
        check("set RTL AGC", unsafe {
            ffi::rtlsdr_set_agc_mode(self.handle.ptr(), c_int::from(on))
        })
    }
}

#[derive(Debug)]
struct RtlStream {
    handle: Arc<Handle>,
}

/// What the C callback works with. Lives on the stack of [`RtlStream::run`].
struct Context<'a, 'sink> {
    handle: &'a Handle,
    sink: &'a mut SampleSink<'sink>,
    /// Allocated before reading starts, so the callback never allocates.
    samples: Vec<Complex32>,
    panic: Option<Box<dyn Any + Send>>,
}

/// # Safety
///
/// `ctx` must point to the [`Context`] passed to `rtlsdr_read_async`, and `buf` to `len` bytes.
unsafe extern "C" fn on_samples(buf: *mut c_uchar, len: u32, ctx: *mut c_void) {
    // SAFETY: guaranteed by the caller; the library runs one callback at a time.
    let context = unsafe { &mut *ctx.cast::<Context<'_, '_>>() };
    if context.handle.stop.load(Ordering::SeqCst) {
        // SAFETY: the device is open. Needed if the stop came before the read had started.
        unsafe { ffi::rtlsdr_cancel_async(context.handle.ptr()) };
        return;
    }
    // SAFETY: guaranteed by the caller.
    let bytes = unsafe { std::slice::from_raw_parts(buf, len as usize) };
    // A panic must not unwind into C, which would abort the program.
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        for chunk in bytes.chunks(BUFFER_BYTES as usize) {
            samples_from_u8(chunk, &mut context.samples);
            if (context.sink)(&context.samples).is_break() {
                return ControlFlow::Break(());
            }
        }
        ControlFlow::Continue(())
    }));
    match outcome {
        Ok(ControlFlow::Continue(())) => {},
        Ok(ControlFlow::Break(())) => context.handle.request_stop(),
        Err(panic) => {
            context.panic = Some(panic);
            context.handle.request_stop();
        },
    }
}

impl SampleStream for RtlStream {
    fn run(&mut self, sink: &mut SampleSink<'_>) -> Result<(), DeviceError> {
        let handle: &Handle = &self.handle;
        // A stop requested before this call ends it at once.
        if handle.stop.swap(false, Ordering::SeqCst) {
            return Ok(());
        }
        // SAFETY: the device is open while `handle` lives.
        check("reset buffer", unsafe {
            ffi::rtlsdr_reset_buffer(handle.ptr())
        })?;

        let mut context = Context {
            handle,
            sink,
            samples: Vec::with_capacity(BLOCK_SAMPLES),
            panic: None,
        };
        // SAFETY: `context` outlives this blocking call, and nothing else touches it meanwhile.
        let code = unsafe {
            ffi::rtlsdr_read_async(
                handle.ptr(),
                on_samples,
                (&raw mut context).cast::<c_void>(),
                BUFFER_COUNT,
                BUFFER_BYTES,
            )
        };
        let stopped = handle.stop.swap(false, Ordering::SeqCst);
        if let Some(panic) = context.panic {
            resume_unwind(panic);
        }
        if stopped {
            Ok(())
        } else {
            // The library also returns when the radio is unplugged, sometimes with code 0.
            Err(DeviceError::Disconnected { code })
        }
    }

    fn stop_handle(&self) -> StopHandle {
        // Weak, so that a handle kept elsewhere does not hold the radio open.
        let handle = Arc::downgrade(&self.handle);
        StopHandle::new(move || {
            if let Some(handle) = handle.upgrade() {
                handle.request_stop();
            }
        })
    }
}
