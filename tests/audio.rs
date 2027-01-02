use rym::audio::Clip;

fn tone(hz: f32, rate: u32) -> Vec<f32> {
    (0..rate)
        .map(|i| (std::f32::consts::TAU * hz * i as f32 / rate as f32).sin())
        .collect()
}

fn rms(samples: &[f32]) -> f32 {
    (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt()
}

#[test]
fn resampling_keeps_speech_and_removes_what_would_alias() {
    for rate in [44_100, 48_000] {
        let clip = |hz| Clip::from_interleaved(&tone(hz, rate), 1, rate).unwrap();
        assert_eq!(clip(1_000.0).samples().len(), Clip::RATE as usize);
        assert!((rms(clip(1_000.0).samples()) - 0.707).abs() < 0.01);
        assert!(rms(&clip(10_000.0).samples()[1_000..15_000]) < 0.001);
    }
}

#[test]
fn channels_are_averaged() {
    let clip = Clip::from_interleaved(&[0.5, 0.1, -0.2, 0.4], 2, Clip::RATE).unwrap();
    for (got, want) in clip.samples().iter().zip([0.3, 0.1]) {
        assert!((got - want).abs() < 1e-6);
    }
    assert_eq!(clip.samples().len(), 2);
}
