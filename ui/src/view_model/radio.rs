//! The part of the view model for the sample rate and the tuner's filter.

use messages::{CaptureDelay, Command, DeviceSettings, SampleRate, TunerBandwidth, VfoSettings};

use super::ViewModel;

/// The sample rates offered (answer CG). The config may hold another, which is listed with them.
const RATES_HZ: [u32; 9] = [
    250_000, 1_024_000, 1_536_000, 1_920_000, 2_048_000, 2_400_000, 2_560_000, 2_880_000, 3_200_000,
];

/// The delays offered (answer CV). The config may hold another, which is listed with them.
const DELAYS_MS: [u32; 5] = [100, 250, 500, 1_000, 2_000];

impl ViewModel {
    /// How the radio is set, once known.
    pub(crate) fn device_settings(&self) -> Option<DeviceSettings> {
        Some(self.state.as_ref()?.device)
    }

    /// No delay, then the lengths.
    fn delays(&self) -> Vec<Option<CaptureDelay>> {
        let mut delays: Vec<_> = DELAYS_MS
            .into_iter()
            .filter_map(CaptureDelay::from_ms)
            .collect();
        if let Some(current) = self
            .device_settings()
            .and_then(|device| device.capture_delay)
            && !delays.contains(&current)
        {
            delays.push(current);
            delays.sort();
        }
        std::iter::once(None)
            .chain(delays.into_iter().map(Some))
            .collect()
    }

    pub(crate) fn delay_names(&self) -> Vec<String> {
        self.delays()
            .into_iter()
            .map(|delay| {
                delay.map_or_else(
                    || "None".to_owned(),
                    |delay| format!("{} s", f64::from(delay.ms()) / 1e3),
                )
            })
            .collect()
    }

    pub(crate) fn delay_index(&self) -> i32 {
        let current = self
            .device_settings()
            .and_then(|device| device.capture_delay);
        position(&self.delays(), Some(&current))
    }

    pub(crate) fn choose_delay(&mut self, index: i32) -> Option<Command> {
        let delay = *self.delays().get(usize::try_from(index).ok()?)?;
        if self.device_settings()?.capture_delay == delay {
            return None;
        }
        self.error = None;
        Some(Command::SetCaptureDelay(delay))
    }

    /// The sample rate and filter in use, once known.
    pub(crate) fn capture(&self) -> Option<(SampleRate, Option<TunerBandwidth>)> {
        let device = &self.state.as_ref()?.device;
        Some((device.sample_rate, device.tuner_bandwidth))
    }

    /// Everything about how the receiver is set, once known.
    pub(crate) fn tuned(&self) -> Option<(DeviceSettings, VfoSettings)> {
        let state = self.state.as_ref()?;
        Some((state.device, state.active()?.settings))
    }

    fn rates(&self) -> Vec<SampleRate> {
        let mut rates: Vec<_> = RATES_HZ
            .into_iter()
            .filter_map(SampleRate::from_hz)
            .collect();
        if let Some((rate, _)) = self.capture()
            && !rates.contains(&rate)
        {
            rates.push(rate);
            rates.sort_by_key(|rate| rate.hz());
        }
        rates
    }

    pub(crate) fn rate_names(&self) -> Vec<String> {
        self.rates()
            .iter()
            .map(|rate| format!("{} MS/s", f64::from(rate.hz()) / 1e6))
            .collect()
    }

    pub(crate) fn rate_index(&self) -> i32 {
        let current = self.capture().map(|(rate, _)| rate);
        position(&self.rates(), current.as_ref())
    }

    pub(crate) fn choose_rate(&mut self, index: i32) -> Option<Command> {
        let rate = *self.rates().get(usize::try_from(index).ok()?)?;
        if self.capture()?.0 == rate {
            return None;
        }
        self.error = None;
        Some(Command::SetSampleRate(rate))
    }

    /// Automatic, then the radio's widths that suit the sample rate. The one in use is listed
    /// even before the radio has said what it has.
    fn filters(&self) -> Vec<Option<TunerBandwidth>> {
        let Some((rate, current)) = self.capture() else {
            return vec![None];
        };
        let mut widths = TunerBandwidth::offered(&self.filters, rate).to_vec();
        if let Some(current) = current
            && !widths.contains(&current)
        {
            widths.push(current);
            widths.sort();
        }
        std::iter::once(None)
            .chain(widths.into_iter().map(Some))
            .collect()
    }

    pub(crate) fn filter_names(&self) -> Vec<String> {
        self.filters()
            .into_iter()
            .map(|width| {
                width.map_or_else(
                    || "Automatic".to_owned(),
                    |width| format!("{} MHz", f64::from(width.hz()) / 1e6),
                )
            })
            .collect()
    }

    pub(crate) fn filter_index(&self) -> i32 {
        let current = self.capture().and_then(|(_, filter)| filter);
        position(&self.filters(), Some(&current))
    }

    pub(crate) fn choose_filter(&mut self, index: i32) -> Option<Command> {
        let filter = *self.filters().get(usize::try_from(index).ok()?)?;
        if self.capture()?.1 == filter {
            return None;
        }
        self.error = None;
        Some(Command::SetTunerBandwidth(filter))
    }

    /// What to say while samples are being lost, otherwise nothing.
    pub(crate) fn losing_text(&self) -> &'static str {
        if self.losing {
            "Samples are being lost: try a lower sample rate"
        } else {
            ""
        }
    }
}

fn position<T: PartialEq>(list: &[T], item: Option<&T>) -> i32 {
    item.and_then(|item| list.iter().position(|other| other == item))
        .and_then(|index| i32::try_from(index).ok())
        .unwrap_or(-1)
}

#[cfg(test)]
mod tests {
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
}
