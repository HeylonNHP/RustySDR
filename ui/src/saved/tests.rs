use super::*;

fn layout() -> Layout {
    Layout {
        width: 1_000,
        height: 700,
        maximized: false,
        panel_shown: true,
        panel_on_right: false,
        panel_width: 300,
        plot_percent: 33,
        folded_sections: Vec::new(),
        scanner: ScannerStart {
            settings: ScannerSaved {
                range: true,
                from: String::new(),
                to: String::new(),
                threshold_db: -60.0,
                settle_ms: "10".to_owned(),
                resume_s: "2".to_owned(),
                hold_s: String::new(),
                excluded_hz: Vec::new(),
            },
            channels_csv: String::new(),
        },
    }
}

#[test]
fn a_size_is_saved_once_it_holds_and_never_while_maximized() {
    let mut watch = WindowWatch::new(&layout());
    assert_eq!(watch.observe((1_000, 700), false), []);
    assert_eq!(watch.observe((1_000, 700), false), [], "nothing new");
    assert_eq!(watch.observe((1_100, 700), false), [], "still moving");
    assert_eq!(watch.observe((1_200, 800), false), []);
    assert_eq!(
        watch.observe((1_200, 800), false),
        [Saved::WindowSize {
            width: 1_200,
            height: 800
        }]
    );
    assert_eq!(watch.observe((1_920, 1_050), true), []);
    assert_eq!(
        watch.observe((1_920, 1_050), true),
        [Saved::Maximized(true)]
    );
    assert_eq!(watch.observe((1_200, 800), false), []);
    assert_eq!(
        watch.observe((1_200, 800), false),
        [Saved::Maximized(false)]
    );
}
