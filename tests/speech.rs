use rym::audio::Clip;
use rym::speech::Detector;

/// 10 s of a sound that nobody speaks.
fn sound(at: impl Fn(f32, f32) -> f32) -> Vec<f32> {
    let mut random = 0x2545_f491_4f6c_dd1du64;
    let noise = |random: &mut u64| {
        *random ^= *random << 13;
        *random ^= *random >> 7;
        *random ^= *random << 17;
        (*random >> 40) as f32 / (1 << 23) as f32 - 1.0
    };
    let time = |index: usize| index as f32 / 16_000.0;
    (0..160_000)
        .map(|index| at(time(index), noise(&mut random)))
        .collect()
}

fn sine(time: f32, hertz: f32) -> f32 {
    (time * hertz * std::f32::consts::TAU).sin()
}

#[test]
fn speech_is_heard_and_noise_is_not() {
    let mut detector = Detector::load().unwrap();
    let chord = |time: f32| {
        [220.0, 277.2, 329.6]
            .map(|hertz| sine(time, hertz))
            .iter()
            .sum::<f32>()
    };
    let music = |time: f32, _| 0.1 * chord(time) * (0.4 + (-6.0 * (time % 0.5)).exp());
    let knock = |time: f32, _| 0.6 * sine(time, 140.0) * (-32.0 * (time % 0.9)).exp();
    let typing = |time: f32, noise| 0.3 * noise * (-110.0 * (time % 0.23)).exp();
    for (name, sound) in [
        ("silence", sound(|_, _| 0.0)),
        ("hiss", sound(|_, noise| 0.05 * noise)),
        ("music", sound(music)),
        ("knocks", sound(knock)),
        ("typing", sound(typing)),
    ] {
        assert!(!detector.hears_speech(&sound).unwrap(), "{name}");
    }

    let clip = Clip::from_wav("tests/fixtures/meeting.wav".as_ref()).unwrap();
    let speech = clip.samples();
    let loud_music = sound(|time, noise| music(time, noise) * 0.7);
    let both: Vec<f32> = speech.iter().zip(&loud_music).map(|(a, b)| a + b).collect();
    let soft: Vec<f32> = speech.iter().map(|sample| sample * 0.02).collect();
    for (name, speech) in [("speech", speech), ("with music", &both), ("soft", &soft)] {
        assert!(detector.hears_speech(speech).unwrap(), "{name}");
        // Also after a sound without any.
        assert!(!detector.hears_speech(&loud_music).unwrap(), "after {name}");
    }
}
