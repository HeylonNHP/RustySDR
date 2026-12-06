use messages::Event;

use super::*;
use crate::view_model::tests::state;

fn width(hz: u32) -> TunerBandwidth {
    TunerBandwidth::from_hz(hz).expect("width")
}

#[test]
fn rates_are_listed_with_an_odd_one_from_the_config_in_its_place() {
    let mut model = ViewModel::default();
    assert_eq!(model.choose_rate(0), None, "nothing known yet");
    model.apply(Event::State(state(false, None)));
    assert_eq!(model.rate_names()[0], "0.25 MS/s");
    assert_eq!(model.rate_names()[4], "2.048 MS/s");
    assert_eq!(model.rate_index(), 4);
    assert_eq!(model.choose_rate(4), None, "already in use");
    let low = SampleRate::from_hz(250_000).expect("rate");
    assert_eq!(model.choose_rate(0), Some(Command::SetSampleRate(low)));

    let mut odd = state(false, None);
    odd.device.sample_rate = SampleRate::from_hz(2_000_000).expect("rate");
    model.apply(Event::State(odd));
    assert_eq!(model.rate_names().len(), 10);
    assert_eq!(
        model.rate_names()[usize::try_from(model.rate_index()).expect("listed")],
        "2 MS/s"
    );
}

#[test]
fn filters_follow_the_radio_and_the_rate() {
    let mut model = ViewModel::default();
    let mut saved = state(false, None);
    saved.device.tuner_bandwidth = Some(width(900_000));
    model.apply(Event::State(saved));
    // Before the radio has been started.
    assert_eq!(model.filter_names(), ["Automatic", "0.9 MHz"]);
    assert_eq!(model.filter_index(), 1);

    model.apply(Event::TunerFilters(
        [350_000, 900_000, 2_050_000, 2_430_000].map(width).to_vec(),
    ));
    assert_eq!(
        model.filter_names(),
        ["Automatic", "0.35 MHz", "0.9 MHz", "2.05 MHz"],
        "no wider than needed for 2.048 MS/s"
    );
    assert_eq!(model.filter_index(), 2);
    assert_eq!(model.choose_filter(2), None);
    assert_eq!(
        model.choose_filter(0),
        Some(Command::SetTunerBandwidth(None))
    );
    assert_eq!(
        model.choose_filter(1),
        Some(Command::SetTunerBandwidth(Some(width(350_000))))
    );
}

#[test]
fn lost_samples_are_said_while_they_are_happening() {
    let mut model = ViewModel::default();
    model.apply(Event::State(state(true, Some("r0"))));
    assert_eq!(model.losing_text(), "");
    model.apply(Event::Losing(true));
    assert!(model.losing_text().contains("lost"));
    model.apply(Event::Losing(false));
    assert_eq!(model.losing_text(), "");
    model.apply(Event::Losing(true));
    model.apply(Event::State(state(false, Some("r0"))));
    assert_eq!(model.losing_text(), "");
}

#[test]
fn delays_are_none_and_a_few_lengths_with_an_odd_one_in_its_place() {
    let mut model = ViewModel::default();
    assert_eq!(model.choose_delay(1), None, "nothing known yet");
    model.apply(Event::State(state(false, None)));
    assert_eq!(
        model.delay_names(),
        ["None", "0.1 s", "0.25 s", "0.5 s", "1 s", "2 s"]
    );
    assert_eq!(model.delay_index(), 0);
    assert_eq!(model.choose_delay(0), None, "already in use");
    assert_eq!(
        model.choose_delay(4),
        Some(Command::SetCaptureDelay(CaptureDelay::from_ms(1_000)))
    );

    let mut odd = state(false, None);
    odd.device.capture_delay = CaptureDelay::from_ms(750);
    model.apply(Event::State(odd));
    assert_eq!(model.delay_names()[4], "0.75 s");
    assert_eq!(model.delay_index(), 4);
    assert_eq!(model.choose_delay(0), Some(Command::SetCaptureDelay(None)));
}
