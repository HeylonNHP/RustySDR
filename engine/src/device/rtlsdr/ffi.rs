//! Declarations for the parts of `librtlsdr` we call, copied from `rtl-sdr.h`.

use std::ffi::{c_char, c_int, c_uchar, c_void};

/// Opaque device handle.
#[repr(C)]
pub(super) struct Dev {
    _private: [u8; 0],
}

pub(super) type ReadCallback = unsafe extern "C" fn(buf: *mut c_uchar, len: u32, ctx: *mut c_void);

#[link(name = "rtlsdr")]
unsafe extern "C" {
    pub(super) fn rtlsdr_get_device_count() -> u32;
    /// Each buffer must hold 256 bytes.
    pub(super) fn rtlsdr_get_device_usb_strings(
        index: u32,
        manufact: *mut c_char,
        product: *mut c_char,
        serial: *mut c_char,
    ) -> c_int;
    pub(super) fn rtlsdr_open(dev: *mut *mut Dev, index: u32) -> c_int;
    pub(super) fn rtlsdr_close(dev: *mut Dev) -> c_int;
    pub(super) fn rtlsdr_set_center_freq(dev: *mut Dev, freq: u32) -> c_int;
    pub(super) fn rtlsdr_set_sample_rate(dev: *mut Dev, rate: u32) -> c_int;
    /// With a null `gains`, returns how many there are.
    pub(super) fn rtlsdr_get_tuner_gains(dev: *mut Dev, gains: *mut c_int) -> c_int;
    pub(super) fn rtlsdr_set_tuner_gain(dev: *mut Dev, gain: c_int) -> c_int;
    pub(super) fn rtlsdr_set_tuner_gain_mode(dev: *mut Dev, manual: c_int) -> c_int;
    pub(super) fn rtlsdr_set_agc_mode(dev: *mut Dev, on: c_int) -> c_int;
    /// Returns one of the `RTLSDR_TUNER_*` numbers.
    pub(super) fn rtlsdr_get_tuner_type(dev: *mut Dev) -> c_int;
    /// Zero makes the filter follow the sample rate.
    pub(super) fn rtlsdr_set_tuner_bandwidth(dev: *mut Dev, bandwidth: u32) -> c_int;
    pub(super) fn rtlsdr_set_freq_correction(dev: *mut Dev, ppm: c_int) -> c_int;
    pub(super) fn rtlsdr_set_direct_sampling(dev: *mut Dev, mode: c_int) -> c_int;
    pub(super) fn rtlsdr_set_offset_tuning(dev: *mut Dev, on: c_int) -> c_int;
    pub(super) fn rtlsdr_set_bias_tee(dev: *mut Dev, on: c_int) -> c_int;
    pub(super) fn rtlsdr_reset_buffer(dev: *mut Dev) -> c_int;
    pub(super) fn rtlsdr_read_async(
        dev: *mut Dev,
        cb: ReadCallback,
        ctx: *mut c_void,
        buf_num: u32,
        buf_len: u32,
    ) -> c_int;
    pub(super) fn rtlsdr_cancel_async(dev: *mut Dev) -> c_int;
}
