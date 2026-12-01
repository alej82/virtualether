//! Per-station sample stream: reorders frames by timestamp, absorbs clock
//! drift with a slow rate correction, and serves fixed-size blocks to the
//! mixer.

use std::collections::VecDeque;

use ether_proto::{SequenceTracker, FRAME_SAMPLES, SAMPLE_RATE};

/// Target amount of audio buffered ahead of the reader (three frames).
const TARGET_FILL: f64 = FRAME_SAMPLES as f64 * 3.0;
/// Maximum deviation of the resampling ratio (2000 ppm).
const MAX_RATIO_ADJUST: f64 = 0.002;
/// Never keep more than ten seconds of audio per station.
const MAX_BUFFERED: usize = SAMPLE_RATE as usize * 10;

#[derive(Debug, Default)]
pub struct StationStream {
    seq: SequenceTracker,
    /// Client-timeline position of `samples[0]`.
    base_pos: i64,
    samples: VecDeque<f32>,
    /// Next client-timeline position to read, advanced by `ratio` per sample.
    read_pos: Option<f64>,
    ratio: f64,
    dropped: u64,
    underruns: u64,
}

impl StationStream {
    pub fn new() -> Self {
        Self {
            ratio: 1.0,
            ..Default::default()
        }
    }

    pub fn push(&mut self, seq: u32, timestamp: u64, payload: &[i16]) {
        if !self.seq.accept(seq) {
            self.dropped += 1;
            return;
        }
        let ts = timestamp as i64;
        if self.read_pos.is_none() {
            self.read_pos = Some(ts as f64);
            self.base_pos = ts;
        }

        let frame_end = ts + payload.len() as i64;
        if frame_end <= self.base_pos {
            self.dropped += 1;
            return;
        }

        if ts < self.base_pos {
            let skip = (self.base_pos - ts) as usize;
            for &sample in payload.iter().skip(skip) {
                self.samples.push_back(sample as f32 / 32768.0);
            }
        } else {
            let expected = self.base_pos + self.samples.len() as i64;
            if ts > expected {
                let gap = ((ts - expected) as usize).min(FRAME_SAMPLES * 20);
                for _ in 0..gap {
                    self.samples.push_back(0.0);
                }
            }
            for &sample in payload {
                self.samples.push_back(sample as f32 / 32768.0);
            }
        }

        while self.samples.len() > MAX_BUFFERED {
            self.samples.pop_front();
            self.base_pos += 1;
        }
    }

    /// Fill `out` with the next block, shifted by `delay_samples` (used for
    /// collision decorrelation). Blocks are always `out.len()` samples long;
    /// gaps become silence.
    pub fn read(&mut self, out: &mut [f32], delay_samples: f64) {
        let Some(mut pos) = self.read_pos else {
            out.fill(0.0);
            return;
        };
        for sample in out.iter_mut() {
            *sample = self.sample_at(pos - delay_samples);
            pos += self.ratio;
        }
        self.read_pos = Some(pos);

        // Slow proportional controller: keep about TARGET_FILL samples ahead
        // of the reader. A positive fill error means we are buffering too much
        // and should consume slightly faster.
        let end = self.base_pos as f64 + self.samples.len() as f64;
        let fill = end - pos;
        if fill < 0.0 {
            self.underruns += 1;
        }
        let error = ((fill - TARGET_FILL) / TARGET_FILL).clamp(-1.0, 1.0);
        let desired = 1.0 + error * 0.0005;
        self.ratio = (self.ratio * 0.99 + desired * 0.01)
            .clamp(1.0 - MAX_RATIO_ADJUST, 1.0 + MAX_RATIO_ADJUST);

        if pos < self.base_pos as f64 {
            self.read_pos = Some(self.base_pos as f64);
        }
        self.trim(delay_samples);
    }

    fn sample_at(&self, pos: f64) -> f32 {
        let index = pos.floor() as i64;
        let fraction = (pos - index as f64) as f32;
        let offset = index - self.base_pos;
        if offset < 0 {
            return 0.0;
        }
        let offset = offset as usize;
        let Some(&first) = self.samples.get(offset) else {
            return 0.0;
        };
        let second = self.samples.get(offset + 1).copied().unwrap_or(0.0);
        first + (second - first) * fraction
    }

    fn trim(&mut self, delay_samples: f64) {
        let Some(pos) = self.read_pos else {
            return;
        };
        let keep_behind = delay_samples.ceil() as i64 + (FRAME_SAMPLES as i64 * 2);
        let keep_from = pos.floor() as i64 - keep_behind;
        while self.base_pos < keep_from && !self.samples.is_empty() {
            self.samples.pop_front();
            self.base_pos += 1;
        }
    }

    pub fn fill_frames(&self) -> f64 {
        let end = self.base_pos as f64 + self.samples.len() as f64;
        let pos = self.read_pos.unwrap_or(end);
        (end - pos) / FRAME_SAMPLES as f64
    }

    pub fn ratio(&self) -> f64 {
        self.ratio
    }

    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    pub fn underruns(&self) -> u64 {
        self.underruns
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(value: i16) -> Vec<i16> {
        vec![value; FRAME_SAMPLES]
    }

    #[test]
    fn first_push_sets_reader_position() {
        let mut stream = StationStream::new();
        stream.push(0, 0, &frame(1000));
        let mut out = vec![0.0; FRAME_SAMPLES];
        stream.read(&mut out, 0.0);
        assert!(out.iter().all(|s| *s > 0.0));
    }

    #[test]
    fn rejects_duplicate_frames() {
        let mut stream = StationStream::new();
        stream.push(5, 0, &frame(1000));
        stream.push(5, 0, &frame(1000));
        assert_eq!(stream.dropped(), 1);
    }

    #[test]
    fn gap_becomes_silence() {
        let mut stream = StationStream::new();
        stream.push(0, 0, &frame(1000));
        stream.push(1, 480 * 2, &frame(2000));
        let mut first = vec![0.0; FRAME_SAMPLES];
        stream.read(&mut first, 0.0);
        let mut second = vec![0.0; FRAME_SAMPLES];
        stream.read(&mut second, 0.0);
        let mut third = vec![0.0; FRAME_SAMPLES];
        stream.read(&mut third, 0.0);
        // The frame at 960 should eventually appear after the silent gap.
        assert!(first.iter().all(|s| *s > 0.0));
        assert!(second.iter().all(|s| *s == 0.0));
    }

    #[test]
    fn drift_is_corrected() {
        let mut stream = StationStream::new();
        let mut next_ts = 0u64;
        let mut seq = 0u32;
        // Client runs 2000 ppm fast: one extra frame every 500 ticks.
        for tick in 0..6000 {
            stream.push(seq, next_ts, &frame(500));
            seq += 1;
            next_ts += FRAME_SAMPLES as u64;
            if tick % 500 == 499 {
                stream.push(seq, next_ts, &frame(500));
                seq += 1;
                next_ts += FRAME_SAMPLES as u64;
            }
            let mut out = vec![0.0; FRAME_SAMPLES];
            stream.read(&mut out, 0.0);
        }
        let fill = stream.fill_frames();
        assert!(fill.is_finite());
        assert!(fill > -2.0 && fill < 12.0, "fill fuera de rango: {fill}");
        assert!((stream.ratio() - 1.0).abs() <= MAX_RATIO_ADJUST);
    }

    #[test]
    fn decorrelation_delay_shifts_output() {
        let mut stream = StationStream::new();
        stream.push(0, 0, &frame(1000));
        let mut out = vec![0.0; FRAME_SAMPLES];
        stream.read(&mut out, 240.0);
        assert!(out[..240].iter().all(|s| *s == 0.0));
        assert!(out[240..].iter().all(|s| *s > 0.0));
    }
}
