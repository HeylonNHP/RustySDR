use super::*;

#[test]
fn frequencies_are_checked() {
    assert_eq!(frequency_from_mhz(100.1).expect("ok").hz(), 100_100_000);
    assert!(frequency_from_mhz(0.0).is_err());
    assert!(frequency_from_mhz(-3.0).is_err());
    assert!(frequency_from_mhz(f64::NAN).is_err());
}

#[test]
fn the_config_names_are_understood() {
    assert_eq!(window_from_config("hann"), Some(Window::Hann));
    assert_eq!(window_from_config("blackman"), Some(Window::Blackman));
    assert_eq!(window_from_config("square"), None);
    assert_eq!(mode_from_config("fm_w"), Some(DemodMode::FmWide));
    assert_eq!(mode_from_config("fm_n"), Some(DemodMode::FmNarrow));
    assert_eq!(mode_from_config("am"), Some(DemodMode::Am));
    assert_eq!(mode_from_config("cw"), None);
    assert_eq!(de_emphasis_from_config("50us"), Some(DeEmphasis::Us50));
    assert_eq!(de_emphasis_from_config("75us"), Some(DeEmphasis::Us75));
    assert_eq!(de_emphasis_from_config("none"), Some(DeEmphasis::Off));
    assert_eq!(de_emphasis_from_config("what"), None);
}
