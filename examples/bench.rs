use std::path::PathBuf;
use std::time::{Duration, Instant};

use rym::audio::Clip;
use rym::transcribe::Transcriber;

/// `bench <wav> <expected.txt> <rounds> <idle seconds> <model>...`
fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [wav, expected, rounds, idle, models @ ..] = args.as_slice() else {
        anyhow::bail!("usage: bench <wav> <expected.txt> <rounds> <idle seconds> <model>...");
    };
    let clip = Clip::from_wav(wav.as_ref())?;
    let expected = std::fs::read_to_string(expected)?;
    let (rounds, idle) = (rounds.parse()?, Duration::from_secs(idle.parse()?));
    let mut sides = Vec::new();
    for model in models {
        let transcriber = Transcriber::load(model.as_ref())?;
        let name = PathBuf::from(model).file_name().unwrap().to_owned();
        sides.push((name.into_string().unwrap(), transcriber, vec![], 0));
    }
    for _ in 0..rounds {
        for (_, transcriber, times, correct) in &mut sides {
            std::thread::sleep(idle);
            let started = Instant::now();
            let text = transcriber.transcribe(&clip)?;
            times.push(started.elapsed().as_millis());
            *correct += usize::from(text == expected.trim_end());
        }
    }
    for (name, _, mut times, correct) in sides {
        times.sort();
        println!(
            "{name:<32} median {:>4} ms  range {}-{} ms  exact {correct}/{rounds}",
            times[times.len() / 2],
            times[0],
            times[times.len() - 1],
        );
    }
    Ok(())
}
