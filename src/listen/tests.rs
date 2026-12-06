use super::*;

#[test]
fn squelch_is_off_or_a_level_in_range() {
    assert!(parse_squelch("off").expect("off").is_none());
    assert!(parse_squelch("OFF").expect("off").is_none());
    assert_eq!(
        parse_squelch("-45").expect("level").map(Squelch::db),
        Some(-45.0)
    );
    assert!(parse_squelch("5").is_err());
    assert!(parse_squelch("loud").is_err());
}

#[test]
fn frequencies_and_widths_are_checked() {
    assert_eq!(frequency_from_mhz(100.1).expect("ok").hz(), 100_100_000);
    assert!(frequency_from_mhz(0.0).is_err());
    assert!(frequency_from_mhz(-3.0).is_err());
    assert!(frequency_from_mhz(f64::NAN).is_err());
    assert_eq!(width_from_khz(12.5).expect("ok").hz(), 12_500);
    assert!(width_from_khz(0.1).is_err());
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
