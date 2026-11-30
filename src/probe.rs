//! `--probe-radio`: check that samples arrive from the radio at the expected rate.

use std::ops::ControlFlow;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use engine::device;
use messages::{Frequency, SampleRate};

const SAMPLE_RATE_HZ: u32 = 2_048_000;
const CENTER_HZ: u64 = 100_000_000;

pub(crate) fn run(seconds: u64) -> Result<()> {
    let devices = device::list_devices();
    for found in &devices {
        println!("found {}: {}", found.id.0, found.name);
    }
    if devices.len() > 1 {
        bail!("several radios are attached; leave one plugged in");
    }
    let chosen = device::only_device(&devices).context("no radio found")?;
    let mut open = device::open(&chosen.id)?;
    let rate = SampleRate::from_hz(SAMPLE_RATE_HZ).context("sample rate")?;
    let center = Frequency::from_hz(CENTER_HZ).context("frequency")?;
    open.radio.set_sample_rate(rate)?;
    open.radio.set_center_frequency(center)?;

    let duration = Duration::from_secs(seconds);
    let mut samples = 0_u64;
    let mut power = 0.0_f64;
    let mut started: Option<Instant> = None;
    open.stream.run(&mut |block| {
        // Time from the first block, so start-up is not counted.
        let Some(start) = started else {
            started = Some(Instant::now());
            return ControlFlow::Continue(());
        };
        samples += block.len() as u64;
        power += block.iter().map(|s| f64::from(s.norm_sqr())).sum::<f64>();
        if start.elapsed() < duration {
            ControlFlow::Continue(())
        } else {
            ControlFlow::Break(())
        }
    })?;

    let elapsed = started.context("no samples arrived")?.elapsed();
    if samples == 0 {
        bail!("no samples arrived");
    }
    println!(
        "{samples} samples in {:.2} s = {:.0} per second (expected {SAMPLE_RATE_HZ}); \
         mean power {:.1} dBFS",
        elapsed.as_secs_f64(),
        samples as f64 / elapsed.as_secs_f64(),
        10.0 * (power / samples as f64).log10(),
    );
    Ok(())
}
