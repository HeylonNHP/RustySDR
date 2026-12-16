//! The scanner window's logic: what is typed, the channel list, and the scan to ask for.

use messages::{Command, Frequency, ScanMode, ScanPhase, ScanSetup, ScanThreshold, ScanTiming};

use super::{STEPS_HZ, ViewModel, format_mhz, parse_mhz};

/// One entry of the channel list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Channel {
    pub frequency: Frequency,
    /// Left out of the scan when not set.
    pub enabled: bool,
    pub note: String,
}

/// What the scanner window holds, apart from what the engine reports.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ScannerPanel {
    /// Scan a range, not the list.
    pub range: bool,
    pub from: String,
    pub to: String,
    pub threshold_db: f32,
    pub settle_ms: String,
    pub resume_s: String,
    /// Empty or 0 for no limit.
    pub hold_s: String,
    pub channels: Vec<Channel>,
    /// Frequencies the scan never stops on, in rising order, in either mode.
    pub excluded: Vec<Frequency>,
    /// What went wrong with the last thing asked of the window, in plain words.
    pub message: String,
}

impl Default for ScannerPanel {
    fn default() -> Self {
        let timing = ScanTiming::DEFAULT;
        Self {
            range: true,
            from: String::new(),
            to: String::new(),
            threshold_db: ScanThreshold::DEFAULT.db(),
            settle_ms: timing.settle_ms().to_string(),
            resume_s: (f64::from(timing.resume_ms()) / 1e3).to_string(),
            hold_s: String::new(),
            channels: Vec::new(),
            excluded: Vec::new(),
            message: String::new(),
        }
    }
}

impl ViewModel {
    /// A scan is going; the tuning boxes are locked.
    pub(crate) fn scanning(&self) -> bool {
        self.scan != ScanPhase::Stopped
    }

    pub(crate) fn scanner(&self) -> &ScannerPanel {
        &self.scanner
    }

    /// The window's boxes were edited.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn scanner_edited(
        &mut self,
        range: bool,
        from: &str,
        to: &str,
        threshold_db: f32,
        settle_ms: &str,
        resume_s: &str,
        hold_s: &str,
    ) {
        self.scanner = ScannerPanel {
            range,
            from: from.to_owned(),
            to: to.to_owned(),
            threshold_db,
            settle_ms: settle_ms.to_owned(),
            resume_s: resume_s.to_owned(),
            hold_s: hold_s.to_owned(),
            channels: std::mem::take(&mut self.scanner.channels),
            excluded: std::mem::take(&mut self.scanner.excluded),
            message: String::new(),
        };
    }

    /// The scan the window asks for, with the main window's step, or why it cannot be had.
    pub(crate) fn scan_setup(&self) -> Result<ScanSetup, String> {
        let panel = &self.scanner;
        let mode = if panel.range {
            let frequency = |text: &str, name: &str| {
                parse_mhz(text)
                    .ok_or_else(|| format!("The {name} frequency is not a number of MHz."))
            };
            ScanMode::Range {
                from: frequency(&panel.from, "From")?,
                to: frequency(&panel.to, "To")?,
            }
        } else {
            ScanMode::Channels(
                panel
                    .channels
                    .iter()
                    .filter(|channel| channel.enabled)
                    .map(|channel| channel.frequency)
                    .collect(),
            )
        };
        let threshold = ScanThreshold::from_db(panel.threshold_db)
            .ok_or("The level is outside what the spectrum can show.")?;
        let settle = panel
            .settle_ms
            .trim()
            .parse::<u16>()
            .map_err(|_| "Settle time must be a whole number of milliseconds.".to_owned())?;
        let seconds = |text: &str, name: &str| -> Result<f64, String> {
            let text = text.trim();
            if text.is_empty() {
                return Ok(0.0);
            }
            text.replace(',', ".")
                .parse::<f64>()
                .ok()
                .filter(|s| s.is_finite() && *s >= 0.0)
                .ok_or_else(|| format!("{name} must be a number of seconds."))
        };
        let resume = (seconds(&panel.resume_s, "The delay before resuming")? * 1e3).round() as u32;
        let hold = (seconds(&panel.hold_s, "The longest hold")? * 1e3).round() as u32;
        let timing = ScanTiming::new(settle, resume, (hold > 0).then_some(hold)).ok_or(
            "A time is too long: settle up to 1 s, delay up to 30 s, hold up to 10 minutes.",
        )?;
        let setup = ScanSetup {
            mode,
            step_hz: u32::try_from(STEPS_HZ[self.step_index()]).unwrap_or(u32::MAX),
            threshold,
            timing,
            excluded: panel.excluded.clone(),
        };
        if setup.steps().is_none() {
            return Err(if panel.range {
                "The range runs backwards, or has too many steps for a pass.".to_owned()
            } else {
                "Add and tick some channels first.".to_owned()
            });
        }
        Ok(setup)
    }

    /// What one pass is, for the window to show.
    pub(crate) fn scan_size_text(&self) -> String {
        match self.scan_setup() {
            Ok(setup) => {
                let steps = setup.steps().unwrap_or(0);
                if self.scanner.range {
                    format!(
                        "Step {}: {steps} steps in a pass.",
                        ViewModel::step_names()[self.step_index()]
                    )
                } else {
                    format!("{steps} channels in a pass.")
                }
            },
            Err(reason) => reason,
        }
    }

    pub(crate) fn scan_status_text(&self) -> String {
        match self.scan {
            ScanPhase::Stopped => "Not scanning.".to_owned(),
            ScanPhase::Looking => "Looking for a signal…".to_owned(),
            ScanPhase::Holding(f) => format!("Listening to {} MHz.", format_mhz(f)),
            ScanPhase::Waiting(f) => format!("{} MHz has gone quiet; waiting.", format_mhz(f)),
        }
    }

    pub(crate) fn scan_button_text(&self) -> &'static str {
        if self.scanning() {
            "Stop scan"
        } else {
            "Start scan"
        }
    }

    /// The scan button was pressed.
    pub(crate) fn scan_toggle(&mut self) -> Option<Command> {
        if self.scanning() {
            return Some(Command::StopScan);
        }
        match self.scan_setup() {
            Ok(setup) => {
                self.scanner.message.clear();
                Some(Command::StartScan(setup))
            },
            Err(reason) => {
                self.scanner.message = reason;
                None
            },
        }
    }

    pub(crate) fn scan_can_start(&self) -> bool {
        self.running()
    }

    /// The channel list as shown: a tick, the frequency and the note.
    pub(crate) fn channel_names(&self) -> Vec<String> {
        self.scanner
            .channels
            .iter()
            .map(|c| {
                format!(
                    "{} {} MHz  {}",
                    if c.enabled { "☑" } else { "☐" },
                    format_mhz(c.frequency),
                    c.note
                )
            })
            .collect()
    }

    /// A frequency was typed into the list's box.
    pub(crate) fn add_channel(&mut self, text: &str) {
        let Some(frequency) = parse_mhz(text) else {
            self.scanner.message = format!("\u{201c}{text}\u{201d} is not a frequency in MHz.");
            return;
        };
        self.scanner.message.clear();
        if !self
            .scanner
            .channels
            .iter()
            .any(|c| c.frequency == frequency)
        {
            self.scanner.channels.push(Channel {
                frequency,
                enabled: true,
                note: String::new(),
            });
            self.scanner.channels.sort_by_key(|c| c.frequency);
        }
    }

    pub(crate) fn remove_channel(&mut self, index: i32) {
        if let Ok(index) = usize::try_from(index)
            && index < self.scanner.channels.len()
        {
            self.scanner.channels.remove(index);
        }
    }

    pub(crate) fn clear_channels(&mut self) {
        self.scanner.channels.clear();
        self.scanner.message.clear();
    }

    pub(crate) fn toggle_channel(&mut self, index: i32) {
        if let Ok(index) = usize::try_from(index)
            && let Some(channel) = self.scanner.channels.get_mut(index)
        {
            channel.enabled = !channel.enabled;
        }
    }

    /// Replace the list with what a CSV file holds. On a fault the list is left as it was.
    pub(crate) fn import_channels(&mut self, text: &str) {
        match parse_channels(text) {
            Ok(channels) => {
                self.scanner.message = format!("Loaded {} channels.", channels.len());
                self.scanner.channels = channels;
            },
            Err(reason) => self.scanner.message = reason,
        }
    }

    /// Replace the list with a saved one, called `name`. On a fault the list is left as it was.
    pub(crate) fn use_channel_list(&mut self, name: &str, text: &str) {
        match parse_channels(text) {
            Ok(channels) => {
                self.scanner.message = format!(
                    "Loaded \u{201c}{name}\u{201d}: {} channels.",
                    channels.len()
                );
                self.scanner.channels = channels;
            },
            Err(reason) => {
                self.scanner.message = format!("\u{201c}{name}\u{201d} was not used: {reason}");
            },
        }
    }

    pub(crate) fn export_channels(&self) -> String {
        channels_csv(&self.scanner.channels)
    }

    /// The excluded frequencies as shown, in MHz.
    pub(crate) fn excluded_names(&self) -> Vec<String> {
        self.scanner
            .excluded
            .iter()
            .map(|&f| format_mhz(f))
            .collect()
    }

    /// A frequency was typed into the excluded list's box.
    pub(crate) fn add_excluded(&mut self, text: &str) {
        if let Some(frequency) = self.excluded_typed(text) {
            self.put_excluded(frequency);
        }
    }

    /// The excluded frequency at `index` was changed to what is typed.
    pub(crate) fn change_excluded(&mut self, index: i32, text: &str) {
        let Some(index) = usize::try_from(index)
            .ok()
            .filter(|&i| i < self.scanner.excluded.len())
        else {
            "Click an excluded frequency to change it first.".clone_into(&mut self.scanner.message);
            return;
        };
        if let Some(frequency) = self.excluded_typed(text) {
            self.scanner.excluded.remove(index);
            self.put_excluded(frequency);
        }
    }

    pub(crate) fn remove_excluded(&mut self, index: i32) {
        if let Ok(index) = usize::try_from(index)
            && index < self.scanner.excluded.len()
        {
            self.scanner.excluded.remove(index);
        }
    }

    fn excluded_typed(&mut self, text: &str) -> Option<Frequency> {
        let frequency = parse_mhz(text);
        self.scanner.message = if frequency.is_some() {
            String::new()
        } else {
            format!("\u{201c}{text}\u{201d} is not a frequency in MHz.")
        };
        frequency
    }

    /// Add to the excluded list, keeping it in order and without repeats.
    fn put_excluded(&mut self, frequency: Frequency) {
        let list = &mut self.scanner.excluded;
        if let Err(at) = list.binary_search(&frequency) {
            list.insert(at, frequency);
        }
    }

    /// What is kept of the window for next time, apart from the channel list.
    pub(crate) fn scanner_saved(&self) -> crate::saved::ScannerSaved {
        let panel = &self.scanner;
        crate::saved::ScannerSaved {
            range: panel.range,
            from: panel.from.clone(),
            to: panel.to.clone(),
            threshold_db: panel.threshold_db,
            settle_ms: panel.settle_ms.clone(),
            resume_s: panel.resume_s.clone(),
            hold_s: panel.hold_s.clone(),
            excluded_hz: panel.excluded.iter().map(|f| f.hz()).collect(),
        }
    }

    /// Start from what was kept. A channel list that is not readable is dropped, and said.
    pub(crate) fn restore_scanner(&mut self, start: &crate::saved::ScannerStart) {
        let saved = &start.settings;
        self.scanner.range = saved.range;
        self.scanner.from.clone_from(&saved.from);
        self.scanner.to.clone_from(&saved.to);
        self.scanner.threshold_db = saved
            .threshold_db
            .clamp(ScanThreshold::MIN_DB, ScanThreshold::MAX_DB);
        self.scanner.settle_ms.clone_from(&saved.settle_ms);
        self.scanner.resume_s.clone_from(&saved.resume_s);
        self.scanner.hold_s.clone_from(&saved.hold_s);
        // A zero, which no frequency can be, is dropped.
        let mut excluded: Vec<Frequency> = saved
            .excluded_hz
            .iter()
            .filter_map(|&hz| Frequency::from_hz(hz))
            .collect();
        excluded.sort_unstable();
        excluded.dedup();
        self.scanner.excluded = excluded;
        match parse_channels(&start.channels_csv) {
            Ok(channels) => self.scanner.channels = channels,
            Err(reason) => {
                self.scanner.message = format!("The saved channel list was not used: {reason}");
            },
        }
    }

    pub(crate) fn scanner_message(&mut self, message: String) {
        self.scanner.message = message;
    }
}

/// The CSV header: the same columns SDRangel's frequency scanner uses for these three.
const HEADER: &str = "Freq (Hz),Enable,Notes";

/// The list as CSV, one channel a line.
pub(crate) fn channels_csv(channels: &[Channel]) -> String {
    let mut text = format!("{HEADER}\n");
    for channel in channels {
        let note = if channel.note.contains([',', '"', '\n']) {
            format!("\"{}\"", channel.note.replace('"', "\"\""))
        } else {
            channel.note.clone()
        };
        text = format!(
            "{text}{},{},{note}\n",
            channel.frequency.hz(),
            u8::from(channel.enabled)
        );
    }
    text
}

/// Split one CSV line, keeping commas inside double quotes.
fn split_line(line: &str) -> Vec<String> {
    let mut fields = vec![String::new()];
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                chars.next();
                fields.last_mut().expect("a field").push('"');
            },
            '"' => quoted = !quoted,
            ',' if !quoted => fields.push(String::new()),
            c => fields.last_mut().expect("a field").push(c),
        }
    }
    fields
}

/// Channels from CSV text: frequency in hertz, then an optional enable (0, 1, true or false) and
/// a note. A first line that is not a number is a header. Sorted, with duplicates dropped.
pub(crate) fn parse_channels(text: &str) -> Result<Vec<Channel>, String> {
    // Some programs start a UTF-8 file with a byte order mark, which `trim` leaves alone.
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut channels = Vec::new();
    let mut first_row = true;
    for (number, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        // Blank lines do not count: the header is the first line with anything on it.
        let is_first = std::mem::take(&mut first_row);
        let fields = split_line(line);
        let Ok(hz) = fields[0].trim().parse::<u64>() else {
            // A first line that is a number of another kind is not a header: say so.
            let is_number = fields[0].trim().replace(',', ".").parse::<f64>().is_ok();
            if is_first && !is_number {
                continue;
            }
            if is_number {
                return Err(format!(
                    "Line {} is not a whole number of hertz. Frequencies in a file are in hertz, not MHz.",
                    number + 1
                ));
            }
            return Err(format!(
                "Line {} does not start with a frequency in hertz.",
                number + 1
            ));
        };
        let frequency = Frequency::from_hz(hz)
            .ok_or_else(|| format!("Line {} has a frequency of zero.", number + 1))?;
        let enabled = match fields
            .get(1)
            .map(|f| f.trim().to_ascii_lowercase())
            .as_deref()
        {
            None | Some("" | "1" | "true" | "yes") => true,
            Some("0" | "false" | "no") => false,
            Some(_) => {
                return Err(format!(
                    "Line {} has an Enable that is not 0 or 1.",
                    number + 1
                ));
            },
        };
        channels.push(Channel {
            frequency,
            enabled,
            note: fields.get(2).cloned().unwrap_or_default(),
        });
    }
    channels.sort_by_key(|c| c.frequency);
    channels.dedup_by_key(|c| c.frequency);
    Ok(channels)
}

#[cfg(test)]
mod tests;
