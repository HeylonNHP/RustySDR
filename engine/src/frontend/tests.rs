use super::*;

fn rate() -> SampleRate {
    SampleRate::from_hz(2_048_000).expect("rate")
}

#[test]
fn it_is_off_until_switched_on_and_off_again_after() {
    let dc = Complex32::new(0.4, 0.0);
    let (mut front, control) = FrontEnd::new(rate(), false);
    let mut block = vec![dc; 4_096];
    front.process(&mut block);
    assert_eq!(block[100], dc, "off must leave the samples alone");

    control.set_dc_block(true);
    let mut block = vec![dc; 4_096];
    front.process(&mut block);
    assert!(
        block[100].norm() < 1e-3,
        "on removed {} to {}",
        dc,
        block[100]
    );

    control.set_dc_block(false);
    let mut block = vec![dc; 4_096];
    front.process(&mut block);
    assert_eq!(block[100], dc);
}

#[test]
fn switching_on_takes_the_current_level_at_once() {
    let (mut front, control) = FrontEnd::new(rate(), false);
    let mut block = vec![Complex32::new(0.1, 0.1); 100];
    front.process(&mut block);
    control.set_dc_block(true);
    let mut block = vec![Complex32::new(0.9, -0.3); 100];
    front.process(&mut block);
    assert!(block[0].norm() < 1e-3, "first sample was {}", block[0]);
}
