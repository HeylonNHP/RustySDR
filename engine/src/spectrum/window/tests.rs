use super::*;

#[test]
fn every_window_peaks_in_the_middle_and_is_low_at_the_ends() {
    for window in [
        Window::Hann,
        Window::Hamming,
        Window::Blackman,
        Window::Bartlett,
    ] {
        let values = window.values(1_024);
        assert!(
            (values[512] - 1.0).abs() < 1e-5,
            "{window:?}: {}",
            values[512]
        );
        assert!(values[0] < 0.1, "{window:?}: {}", values[0]);
        // Periodic: symmetric about the middle sample.
        assert!((values[100] - values[924]).abs() < 1e-5, "{window:?}");
    }
}
