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
mod tests;
