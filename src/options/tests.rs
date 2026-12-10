use clap::Parser;

use super::*;

#[derive(Debug, Parser)]
struct Line {
    #[command(flatten)]
    window: WindowArgs,
}

fn parse(args: &[&str]) -> WindowArgs {
    Line::try_parse_from(std::iter::once("x").chain(args.iter().copied()))
        .expect("parses")
        .window
}

#[test]
fn squelch_is_off_or_a_level_in_range() {
    let squelch = |text| parse(&["--squelch", text]).squelch();
    assert_eq!(parse(&[]).squelch().expect("absent"), None);
    assert_eq!(squelch("off").expect("off"), Some(SquelchChoice::Off));
    assert_eq!(squelch("OFF").expect("off"), Some(SquelchChoice::Off));
    assert_eq!(
        squelch("-45").expect("level"),
        Squelch::from_db(-45.0).map(SquelchChoice::At)
    );
    assert!(squelch("5").is_err());
    assert!(squelch("loud").is_err());
}

#[test]
fn widths_volumes_and_gains_are_checked() {
    let args = parse(&["--width", "12.5", "--volume", "0.5", "--gain", "-1.5"]);
    assert_eq!(
        args.width().expect("ok").map(ChannelWidth::hz),
        Some(12_500)
    );
    assert_eq!(args.volume().expect("ok").map(Volume::level), Some(0.5));
    assert_eq!(args.gain().expect("ok"), Some(Gain::from_tenths_db(-15)));
    assert!(parse(&["--width", "0.1"]).width().is_err());
    assert!(parse(&["--volume", "2"]).volume().is_err());
    assert!(parse(&["--gain", "NaN"]).gain().is_err());
}
