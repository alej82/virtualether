//! Channel bus: mixes station streams, applies the channel model and produces
//! one mix-minus block per listener.

use std::collections::HashMap;
use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use ether_proto::{ChannelInfo, StationInfo, FRAME_SAMPLES, SAMPLE_RATE};
use rand::Rng;
use tracing::warn;

use crate::config::{ChannelConfig, ServerConfig};
use crate::stream::StationStream;

const MAX_DECORRELATION_DELAY: f64 = SAMPLE_RATE as f64 * 0.020;
const DITHER_AMPLITUDE: f32 = 1.0e-5;

struct Recorder {
    writer: hound::WavWriter<std::io::BufWriter<std::fs::File>>,
}

impl Recorder {
    fn create(path: &Path) -> Result<Self> {
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: SAMPLE_RATE,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let writer = hound::WavWriter::create(path, spec)
            .with_context(|| format!("no se pudo crear el WAV {}", path.display()))?;
        Ok(Self { writer })
    }

    fn write(&mut self, samples: &[i16]) -> Result<()> {
        for &sample in samples {
            self.writer.write_sample(sample)?;
        }
        Ok(())
    }

    fn finalize(self) -> Result<()> {
        self.writer.finalize()?;
        Ok(())
    }
}

struct Station {
    session: u16,
    name: String,
    gain: f32,
    monitor: bool,
    stream: StationStream,
    tx: bool,
    last_tx: Option<Instant>,
    delay: f64,
    level_dbfs: Option<f32>,
    last_seen: Instant,
}

pub struct ChannelBus {
    pub name: String,
    cfg: ChannelConfig,
    stations: HashMap<u16, Station>,
    noise_amp: Option<f32>,
    tx_threshold_dbfs: f32,
    tx_release: Duration,
    recorder: Option<Recorder>,
    last_bus: Vec<i16>,
    tick: u64,
}

impl ChannelBus {
    pub fn new(name: &str, cfg: &ChannelConfig, defaults: &ServerConfig) -> Result<Self> {
        let noise_amp = cfg.noise_dbfs.map(|db| 10f32.powf(db / 20.0) * 3f32.sqrt());
        let tx_threshold_dbfs = cfg.tx_threshold_dbfs.unwrap_or(defaults.tx_threshold_dbfs);
        let tx_release = Duration::from_millis(cfg.tx_release_ms.unwrap_or(defaults.tx_release_ms));
        let recorder = cfg.record.as_deref().map(Recorder::create).transpose()?;
        Ok(Self {
            name: name.to_string(),
            cfg: cfg.clone(),
            stations: HashMap::new(),
            noise_amp,
            tx_threshold_dbfs,
            tx_release,
            recorder,
            last_bus: vec![0; FRAME_SAMPLES],
            tick: 0,
        })
    }

    pub fn add_station(&mut self, session: u16, name: &str, monitor: bool) {
        let gain_db = self.cfg.gain_for(name);
        let gain = 10f32.powf(gain_db / 20.0);
        let delay = if self.cfg.decorrelation {
            rand::thread_rng().gen_range(0.0..MAX_DECORRELATION_DELAY)
        } else {
            0.0
        };
        let now = Instant::now();
        self.stations.insert(
            session,
            Station {
                session,
                name: name.to_string(),
                gain,
                monitor,
                stream: StationStream::new(),
                tx: false,
                last_tx: None,
                delay,
                level_dbfs: None,
                last_seen: now,
            },
        );
    }

    pub fn remove_station(&mut self, session: u16) {
        self.stations.remove(&session);
    }

    pub fn feed(&mut self, session: u16, seq: u32, timestamp: u64, payload: &[i16]) {
        if let Some(station) = self.stations.get_mut(&session) {
            station.stream.push(seq, timestamp, payload);
            station.last_seen = Instant::now();
        }
    }

    pub fn is_busy(&self) -> bool {
        self.stations.values().any(|station| station.tx)
    }

    pub fn station_count(&self) -> usize {
        self.stations.len()
    }

    pub fn last_seen(&self, session: u16) -> Option<Instant> {
        self.stations.get(&session).map(|station| station.last_seen)
    }

    pub fn roster(&self) -> ChannelInfo {
        let mut stations: Vec<StationInfo> = self
            .stations
            .values()
            .map(|station| StationInfo {
                name: station.name.clone(),
                session: station.session,
                tx: station.tx,
                monitor: station.monitor,
                level_dbfs: station.level_dbfs,
                snr_db: self.snr_for(station),
                buffer_frames: Some(station.stream.fill_frames() as f32),
                rate_ppm: Some(((station.stream.ratio() - 1.0) * 1_000_000.0) as f32),
            })
            .collect();
        stations.sort_by(|a, b| a.name.cmp(&b.name));
        ChannelInfo {
            name: self.name.clone(),
            stations,
        }
    }

    fn snr_for(&self, station: &Station) -> Option<f32> {
        if !station.tx {
            return None;
        }
        match (station.level_dbfs, self.cfg.noise_dbfs) {
            (Some(level), Some(noise)) => Some((level - noise).max(0.0)),
            _ => None,
        }
    }

    /// Produce one block of audio per listener. Returns `(session, samples)`.
    pub fn tick(&mut self, now: Instant) -> Vec<(u16, Vec<i16>)> {
        let mut contributions: HashMap<u16, Vec<f32>> = HashMap::with_capacity(self.stations.len());
        let decorrelation = self.cfg.decorrelation;
        let tx_threshold = self.tx_threshold_dbfs;
        let tx_release = self.tx_release;

        for (session, station) in self.stations.iter_mut() {
            let mut samples = vec![0.0f32; FRAME_SAMPLES];
            station.stream.read(&mut samples, station.delay);
            for sample in &mut samples {
                *sample *= station.gain;
            }

            // Measure the station level before dither so a silent station is
            // reported as silent instead of showing the dither floor.
            let level = rms_dbfs(&samples);
            station.level_dbfs = level;
            if let Some(db) = level {
                if db >= tx_threshold {
                    station.tx = true;
                    station.last_tx = Some(now);
                }
            }
            if decorrelation {
                let mut rng = rand::thread_rng();
                for sample in &mut samples {
                    *sample += rng.gen_range(-1.0..1.0) * DITHER_AMPLITUDE;
                }
            }
            if station.tx {
                if let Some(last) = station.last_tx {
                    if now.saturating_duration_since(last) > tx_release {
                        station.tx = false;
                        station.last_tx = None;
                    }
                }
            }
            contributions.insert(*session, samples);
        }

        let noise: Option<Vec<f32>> = self.noise_amp.map(|amp| {
            let mut rng = rand::thread_rng();
            (0..FRAME_SAMPLES)
                .map(|_| rng.gen_range(-1.0..1.0) * amp)
                .collect()
        });

        let mut bus = vec![0.0f32; FRAME_SAMPLES];
        for samples in contributions.values() {
            for (acc, sample) in bus.iter_mut().zip(samples) {
                *acc += sample;
            }
        }
        if let Some(noise) = &noise {
            for (acc, n) in bus.iter_mut().zip(noise) {
                *acc += n;
            }
        }
        soft_limit(&mut bus);
        self.last_bus = bus.iter().map(|s| to_i16(*s)).collect();

        if let Some(recorder) = &mut self.recorder {
            if let Err(error) = recorder.write(&self.last_bus) {
                warn!(canal = %self.name, "grabación falló: {error}");
                self.recorder = None;
            }
        }

        let mut outputs = Vec::with_capacity(self.stations.len());
        for (session, station) in &self.stations {
            let mut mix = vec![0.0f32; FRAME_SAMPLES];
            for (source, samples) in &contributions {
                if source == session && !station.monitor {
                    continue;
                }
                for (acc, sample) in mix.iter_mut().zip(samples) {
                    *acc += sample;
                }
            }
            if let Some(noise) = &noise {
                for (acc, n) in mix.iter_mut().zip(noise) {
                    *acc += n;
                }
            }
            soft_limit(&mut mix);
            outputs.push((*session, mix.iter().map(|s| to_i16(*s)).collect()));
        }

        self.tick += 1;
        outputs
    }

    pub fn last_bus(&self) -> &[i16] {
        &self.last_bus
    }

    pub fn shutdown(&mut self) -> Result<()> {
        if let Some(recorder) = self.recorder.take() {
            recorder.finalize()?;
        }
        Ok(())
    }

    /// Test hook: force a station's decorrelation delay in samples.
    pub fn set_delay(&mut self, session: u16, delay: f64) {
        if let Some(station) = self.stations.get_mut(&session) {
            station.delay = delay;
        }
    }
}

pub fn rms_dbfs(samples: &[f32]) -> Option<f32> {
    if samples.is_empty() {
        return None;
    }
    let sum: f32 = samples.iter().map(|s| s * s).sum();
    let rms = (sum / samples.len() as f32).sqrt();
    if rms <= 1.0e-9 {
        None
    } else {
        Some(20.0 * rms.log10())
    }
}

fn soft_limit(samples: &mut [f32]) {
    for sample in samples {
        *sample = soft_limit_sample(*sample);
    }
}

fn soft_limit_sample(x: f32) -> f32 {
    const THRESHOLD: f32 = 0.7;
    if x.abs() <= THRESHOLD {
        x
    } else {
        let sign = x.signum();
        let over = (x.abs() - THRESHOLD) / (1.0 - THRESHOLD);
        sign * (THRESHOLD + (1.0 - THRESHOLD) * over.tanh())
    }
}

fn to_i16(sample: f32) -> i16 {
    (sample.clamp(-1.0, 1.0) * 32767.0).round() as i16
}

#[cfg(test)]
mod tests {
    use super::*;
    use ether_proto::FRAME_SAMPLES;

    fn config() -> ServerConfig {
        ServerConfig {
            token: "t".into(),
            bind: "127.0.0.1:0".into(),
            ..Default::default()
        }
    }

    fn frame(value: i16) -> Vec<i16> {
        vec![value; FRAME_SAMPLES]
    }

    #[test]
    fn mix_minus_excludes_sender() {
        let defaults = config();
        let mut bus = ChannelBus::new("20m", &ChannelConfig::default(), &defaults).unwrap();
        bus.add_station(1, "a", false);
        bus.add_station(2, "b", false);
        bus.set_delay(1, 0.0);
        bus.set_delay(2, 0.0);
        bus.feed(1, 0, 0, &frame(10_000));
        let outputs = bus.tick(Instant::now());
        let a = outputs.iter().find(|(id, _)| *id == 1).unwrap();
        let b = outputs.iter().find(|(id, _)| *id == 2).unwrap();
        assert!(a.1.iter().all(|s| s.abs() < 100));
        assert!(b.1.iter().any(|s| s.abs() > 1000));
    }

    #[test]
    fn monitor_includes_self() {
        let defaults = config();
        let mut bus = ChannelBus::new("20m", &ChannelConfig::default(), &defaults).unwrap();
        bus.add_station(1, "a", true);
        bus.set_delay(1, 0.0);
        bus.feed(1, 0, 0, &frame(10_000));
        let outputs = bus.tick(Instant::now());
        assert!(outputs[0].1.iter().any(|s| s.abs() > 1000));
    }

    #[test]
    fn soft_limit_does_not_wrap() {
        let defaults = config();
        let mut bus = ChannelBus::new("20m", &ChannelConfig::default(), &defaults).unwrap();
        bus.add_station(1, "a", false);
        bus.add_station(2, "b", false);
        bus.set_delay(2, 0.0);
        bus.set_delay(1, 0.0);
        bus.feed(1, 0, 0, &frame(32_000));
        bus.feed(2, 0, 0, &frame(32_000));
        bus.tick(Instant::now());
        assert!(bus.last_bus().iter().all(|s| *s > 30_000));
    }

    #[test]
    fn noise_floor_has_expected_level() {
        let defaults = config();
        let cfg = ChannelConfig {
            noise_dbfs: Some(-80.0),
            ..Default::default()
        };
        let mut bus = ChannelBus::new("20m", &cfg, &defaults).unwrap();
        bus.tick(Instant::now());
        let samples: Vec<f32> = bus.last_bus().iter().map(|s| *s as f32 / 32768.0).collect();
        let level = rms_dbfs(&samples).unwrap();
        assert!((level - (-80.0)).abs() < 4.0, "nivel medido {level} dBFS");
    }

    #[test]
    fn decorrelation_breaks_coherent_sum() {
        let defaults = config();
        let mut bus = ChannelBus::new("20m", &ChannelConfig::default(), &defaults).unwrap();
        bus.add_station(1, "a", false);
        bus.add_station(2, "b", false);
        bus.set_delay(1, 0.0);
        bus.set_delay(2, FRAME_SAMPLES as f64 / 2.0);
        let mut first = vec![0i16; FRAME_SAMPLES];
        first[10] = 20_000;
        let mut second = vec![0i16; FRAME_SAMPLES];
        second[10] = 20_000;
        bus.feed(1, 0, 0, &first);
        bus.feed(2, 0, 0, &second);
        bus.tick(Instant::now());
        // With a half-frame delay the two impulses do not overlap, so no sample
        // reaches the coherent 2x amplitude.
        let peak = bus.last_bus().iter().map(|s| s.abs()).max().unwrap();
        assert!(peak < 30_000, "peak {peak} sugiere suma coherente");
    }

    #[test]
    fn tx_detection_uses_hysteresis() {
        let defaults = config();
        let mut bus = ChannelBus::new("20m", &ChannelConfig::default(), &defaults).unwrap();
        bus.add_station(1, "a", false);
        bus.set_delay(1, 0.0);
        let now = Instant::now();
        bus.feed(1, 0, 0, &frame(10_000));
        bus.tick(now);
        assert!(bus.roster().stations[0].tx);
        bus.feed(1, 1, 480, &frame(0));
        bus.tick(now + Duration::from_secs(5));
        assert!(!bus.roster().stations[0].tx);
    }
}
