use messages::{Event, ModelDownload, NoiseMethod};

use crate::view_model::tests::{model, state};

#[test]
fn the_question_is_asked_then_the_progress_shown_then_the_choice_made_again() {
    let mut view = model(1, state(false, Some("r0")));
    assert_eq!(view.model_phase(), 0);
    view.apply(Event::ModelNeeded);
    assert_eq!(view.model_phase(), 1);
    assert!(view.model_text().contains("Download it now?"));

    view.model_download_asked();
    assert_eq!(view.model_phase(), 2);
    view.apply(Event::ModelDownload(ModelDownload::Progress {
        received: 5_000_000,
        total: Some(10_000_000),
    }));
    assert!((view.model_fraction() - 0.5).abs() < 1e-6);
    assert_eq!(view.model_text(), "Downloading the model: 5.0 of 10.0 MB");
    // Asked again while it downloads, it does not ask again.
    view.apply(Event::ModelNeeded);
    assert_eq!(view.model_phase(), 2);

    assert_eq!(view.take_model_retry(), None);
    view.apply(Event::ModelDownload(ModelDownload::Finished));
    assert_eq!(view.model_phase(), 0);
    let retry = view.take_model_retry().expect("the choice is made again");
    let messages::Command::SetNoiseReduction { reduction, .. } = retry else {
        panic!("{retry:?}");
    };
    assert_eq!(reduction.method(), NoiseMethod::Neural);
    // Once only.
    assert_eq!(view.take_model_retry(), None);
}

#[test]
fn a_failed_download_says_so_and_a_declined_or_cancelled_one_does_not() {
    let mut view = model(1, state(false, Some("r0")));
    view.apply(Event::ModelNeeded);
    view.model_declined();
    assert_eq!(view.model_phase(), 0);

    view.apply(Event::ModelNeeded);
    view.apply(Event::ModelDownload(ModelDownload::Cancelled));
    assert_eq!(view.model_phase(), 0);
    assert_eq!(view.error(), "");

    view.model_download_asked();
    view.apply(Event::ModelDownload(ModelDownload::Failed(
        "no network".to_owned(),
    )));
    assert_eq!(view.model_phase(), 0);
    assert_eq!(view.error(), "no network");
    assert_eq!(view.take_model_retry(), None);
}
