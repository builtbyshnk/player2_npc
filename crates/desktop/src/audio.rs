use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SizedSample, Stream};
use std::io::Cursor;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

pub fn microphones() -> Vec<String> {
    cpal::default_host()
        .input_devices()
        .ok()
        .into_iter()
        .flatten()
        .filter_map(|device| {
            device
                .description()
                .ok()
                .map(|description| description.name().to_owned())
        })
        .collect()
}

pub struct Recording {
    stream: Stream,
    samples: Arc<Mutex<Vec<i16>>>,
    sample_rate: u32,
    failed: Arc<std::sync::atomic::AtomicBool>,
}

impl Recording {
    pub fn start(wanted: Option<&str>) -> Result<Self, String> {
        let host = cpal::default_host();
        let device = match wanted {
            Some(name) => host.input_devices().ok().and_then(|mut devices| {
                devices.find(|device| {
                    device
                        .description()
                        .is_ok_and(|description| description.name() == name)
                })
            }),
            None => host.default_input_device(),
        }
        .ok_or("The selected microphone is unavailable")?;
        let supported = device
            .default_input_config()
            .map_err(|_| "Could not configure the microphone")?;
        let config = supported.config();
        let samples = Arc::new(Mutex::new(Vec::new()));
        let failed = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stream = match supported.sample_format() {
            cpal::SampleFormat::F32 => {
                capture::<f32>(&device, &config, samples.clone(), failed.clone())
            }
            cpal::SampleFormat::I16 => {
                capture::<i16>(&device, &config, samples.clone(), failed.clone())
            }
            cpal::SampleFormat::U16 => {
                capture::<u16>(&device, &config, samples.clone(), failed.clone())
            }
            _ => return Err("Unsupported microphone format".into()),
        }
        .map_err(|_| "Could not open the microphone")?;
        stream.play().map_err(|_| "Could not start recording")?;
        Ok(Self {
            stream,
            samples,
            sample_rate: config.sample_rate,
            failed,
        })
    }

    pub fn finish(self) -> Result<(Vec<u8>, u16), String> {
        drop(self.stream);
        if self.failed.load(std::sync::atomic::Ordering::Relaxed) {
            return Err("The microphone disconnected".into());
        }
        let samples = self.samples.lock().map_err(|_| "Incomplete recording")?;
        if samples.len() < (self.sample_rate / 8) as usize {
            return Err("Hold the key long enough to speak".into());
        }
        let peak = samples
            .iter()
            .map(|sample| sample.unsigned_abs())
            .max()
            .unwrap_or(0);
        let mut bytes = Vec::new();
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: self.sample_rate,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut wav = hound::WavWriter::new(Cursor::new(&mut bytes), spec)
            .map_err(|_| "Could not encode recording")?;
        for sample in samples.iter().copied() {
            wav.write_sample(sample)
                .map_err(|_| "Could not encode recording")?;
        }
        wav.finalize().map_err(|_| "Could not finish recording")?;
        Ok((bytes, peak))
    }
}

fn capture<T: SizedSample + Sample>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    samples: Arc<Mutex<Vec<i16>>>,
    failed: Arc<std::sync::atomic::AtomicBool>,
) -> Result<Stream, cpal::Error>
where
    i16: FromSample<T>,
{
    let channels = usize::from(config.channels);
    let limit = config.sample_rate as usize * 20;
    device.build_input_stream(
        *config,
        move |input: &[T], _| {
            if let Ok(mut output) = samples.lock() {
                let remaining = limit.saturating_sub(output.len());
                output.extend(input.chunks_exact(channels).take(remaining).map(|frame| {
                    let total: i64 = frame
                        .iter()
                        .map(|sample| i64::from(i16::from_sample(*sample)))
                        .sum();
                    (total / channels as i64) as i16
                }));
            }
        },
        move |_| failed.store(true, std::sync::atomic::Ordering::Relaxed),
        None,
    )
}

// Groq streams WAV with unknown RIFF and data lengths (0xffffffff). Once the
// response is buffered, replace those sentinels with the actual lengths.
fn finish_streamed_wav(wav: &mut [u8]) -> Result<(), String> {
    if wav.len() < 12 || &wav[..4] != b"RIFF" || &wav[8..12] != b"WAVE" {
        return Err("The provider returned unreadable audio".into());
    }
    let total = u32::try_from(wav.len() - 8).map_err(|_| "Audio reply is too large")?;
    if wav[4..8] == u32::MAX.to_le_bytes() {
        wav[4..8].copy_from_slice(&total.to_le_bytes());
    }
    let mut offset = 12usize;
    while offset + 8 <= wav.len() {
        let length = u32::from_le_bytes(wav[offset + 4..offset + 8].try_into().unwrap());
        if &wav[offset..offset + 4] == b"data" && length == u32::MAX {
            let actual =
                u32::try_from(wav.len() - offset - 8).map_err(|_| "Audio reply is too large")?;
            wav[offset + 4..offset + 8].copy_from_slice(&actual.to_le_bytes());
            return Ok(());
        }
        let Some(next) = offset
            .checked_add(8)
            .and_then(|n| n.checked_add(length as usize))
            .and_then(|n| n.checked_add((length & 1) as usize))
        else {
            return Err("The provider returned unreadable audio".into());
        };
        offset = next;
    }
    Ok(())
}

pub fn play(mut wav: Vec<u8>) -> Result<(), String> {
    finish_streamed_wav(&mut wav)?;
    let mut reader = hound::WavReader::new(Cursor::new(wav))
        .map_err(|_| "The provider returned unreadable audio")?;
    let spec = reader.spec();
    let channels = usize::from(spec.channels);
    if channels == 0 || spec.sample_rate == 0 || spec.bits_per_sample != 16 {
        return Err("The provider returned an unsupported audio format".into());
    }
    let samples: Vec<i16> = reader
        .samples::<i16>()
        .collect::<Result<_, _>>()
        .map_err(|_| "Could not decode the reply")?;
    let device = cpal::default_host()
        .default_output_device()
        .ok_or("Audio output is unavailable")?;
    let supported = device
        .default_output_config()
        .map_err(|_| "Could not configure audio output")?;
    let config = supported.config();
    let (done, wait) = mpsc::sync_channel(1);
    let stream = match supported.sample_format() {
        cpal::SampleFormat::F32 => {
            output::<f32>(&device, &config, channels, spec.sample_rate, samples, done)
        }
        cpal::SampleFormat::I16 => {
            output::<i16>(&device, &config, channels, spec.sample_rate, samples, done)
        }
        cpal::SampleFormat::U16 => {
            output::<u16>(&device, &config, channels, spec.sample_rate, samples, done)
        }
        _ => return Err("Unsupported audio output format".into()),
    }
    .map_err(|_| "Could not open audio output")?;
    stream.play().map_err(|_| "Could not play reply audio")?;
    wait.recv_timeout(Duration::from_secs(30))
        .map_err(|_| "Audio playback timed out")?;
    std::thread::sleep(Duration::from_millis(75));
    Ok(())
}

fn output<T: SizedSample + FromSample<i16>>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    channels: usize,
    rate: u32,
    samples: Vec<i16>,
    done: mpsc::SyncSender<()>,
) -> Result<Stream, cpal::Error> {
    let step = f64::from(rate) / f64::from(config.sample_rate);
    let output_channels = usize::from(config.channels);
    let mut index = 0.0;
    let on_error = done.clone();
    device.build_output_stream(
        *config,
        move |output: &mut [T], _| {
            for frame in output.chunks_exact_mut(output_channels) {
                let at = index as usize * channels;
                let sample = samples.get(at).copied().unwrap_or(0);
                frame.fill(T::from_sample(sample));
                if at >= samples.len() {
                    let _ = done.try_send(());
                }
                index += step;
            }
        },
        move |_| {
            let _ = on_error.try_send(());
        },
        None,
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn rejects_incomplete_or_invalid_wav_headers() {
        for header in [&b"RIFF"[..], b"RIFF\x00\x00\x00\x00AVI "] {
            assert!(super::finish_streamed_wav(&mut header.to_vec()).is_err());
        }
    }

    #[test]
    fn fixes_streamed_wav_lengths_after_other_chunks() {
        let mut wav =
            b"RIFF\xff\xff\xff\xffWAVEJUNK\x01\x00\x00\x00x\x00data\xff\xff\xff\xff\x01\x02\x03\x04"
                .to_vec();
        super::finish_streamed_wav(&mut wav).unwrap();
        assert_eq!(
            u32::from_le_bytes(wav[4..8].try_into().unwrap()) as usize,
            wav.len() - 8
        );
        assert_eq!(&wav[26..30], &4u32.to_le_bytes());
        assert_eq!(&wav[30..], &[1, 2, 3, 4]);
    }
}
