//! Audio backends: a virtual sink/source pair on Linux and a headless stub.

use std::io::{Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use ether_proto::{FRAME_SAMPLES, SAMPLE_RATE};
use pipewire as pw;
use pw::{properties::properties, spa};
use spa::pod::Pod;
use tokio::sync::mpsc;
use tokio::sync::mpsc::error::TryRecvError;

#[derive(Debug, Clone)]
pub struct DeviceNames {
    pub sink: String,
    pub source: String,
    pub backend: &'static str,
}

/// Captured audio coming from the sink, and playback audio going to the source.
pub type AudioChannels = (mpsc::Receiver<Vec<i16>>, mpsc::Sender<Vec<i16>>);

pub trait AudioBackend: Send {
    fn names(&self) -> DeviceNames;
    /// Returns `(captured_audio, playback_audio)`. Call once.
    fn split(&mut self) -> Result<AudioChannels>;
    fn shutdown(&mut self);
}

pub fn sanitize(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "VirtualEther".to_string()
    } else {
        cleaned
    }
}

pub struct PulseBackend {
    names: DeviceNames,
    modules: Vec<String>,
    parec: Option<Child>,
    pacat: Option<Child>,
    threads: Vec<JoinHandle<()>>,
    split_done: bool,
    shutdown_done: bool,
}

impl PulseBackend {
    pub fn create(device: &str) -> Result<Self> {
        if Command::new("pactl").arg("--version").output().is_err() {
            bail!("pactl no está disponible; probá --backend null");
        }
        let base = sanitize(device);
        let sink = base.clone();
        let in_sink = format!("{base}_In");
        let source = format!("{base}_Mic");

        unload_residuals(&[&sink, &in_sink, &source]);

        let modules = vec![
            run_pactl(&[
                "load-module",
                "module-null-sink",
                &format!("sink_name={sink}"),
                &format!("sink_properties=device.description={sink}"),
            ])?,
            run_pactl(&[
                "load-module",
                "module-null-sink",
                &format!("sink_name={in_sink}"),
                &format!("sink_properties=device.description={in_sink}"),
            ])?,
            run_pactl(&[
                "load-module",
                "module-remap-source",
                &format!("master={in_sink}.monitor"),
                &format!("source_name={source}"),
                &format!("source_properties=device.description={source}"),
            ])?,
        ];

        let parec = Command::new("parec")
            .args([
                &format!("--device={sink}.monitor"),
                "--format=s16le",
                "--rate=48000",
                "--channels=1",
                "--raw",
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context("no se pudo iniciar parec")?;
        let pacat = Command::new("pacat")
            .args([
                "--playback",
                &format!("--device={in_sink}"),
                "--format=s16le",
                "--rate=48000",
                "--channels=1",
                "--raw",
            ])
            .stdin(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context("no se pudo iniciar pacat")?;

        Ok(Self {
            names: DeviceNames {
                sink,
                source,
                backend: "pulse",
            },
            modules,
            parec: Some(parec),
            pacat: Some(pacat),
            threads: Vec::new(),
            split_done: false,
            shutdown_done: false,
        })
    }
}

impl AudioBackend for PulseBackend {
    fn names(&self) -> DeviceNames {
        self.names.clone()
    }

    fn split(&mut self) -> Result<AudioChannels> {
        if self.split_done {
            bail!("el backend ya fue dividido");
        }
        self.split_done = true;

        let (capture_tx, capture_rx) = mpsc::channel::<Vec<i16>>(64);
        let (playback_tx, mut playback_rx) = mpsc::channel::<Vec<i16>>(64);

        let mut stdout = self
            .parec
            .as_mut()
            .and_then(|child| child.stdout.take())
            .context("parec sin stdout")?;
        let reader = std::thread::spawn(move || {
            let mut buffer = [0u8; FRAME_SAMPLES * 2];
            loop {
                if stdout.read_exact(&mut buffer).is_err() {
                    break;
                }
                let mut samples = vec![0i16; FRAME_SAMPLES];
                for (index, sample) in samples.iter_mut().enumerate() {
                    *sample = i16::from_le_bytes([buffer[index * 2], buffer[index * 2 + 1]]);
                }
                // Drop frames instead of blocking the capture thread when the
                // network side lags; keeps latency bounded.
                let _ = capture_tx.try_send(samples);
            }
        });

        let mut stdin = self
            .pacat
            .as_mut()
            .and_then(|child| child.stdin.take())
            .context("pacat sin stdin")?;
        let writer = std::thread::spawn(move || {
            while let Some(samples) = playback_rx.blocking_recv() {
                let mut buffer = [0u8; FRAME_SAMPLES * 2];
                for (index, sample) in samples.iter().take(FRAME_SAMPLES).enumerate() {
                    buffer[index * 2..index * 2 + 2].copy_from_slice(&sample.to_le_bytes());
                }
                if stdin.write_all(&buffer).is_err() {
                    break;
                }
            }
        });

        self.threads.push(reader);
        self.threads.push(writer);
        Ok((capture_rx, playback_tx))
    }

    fn shutdown(&mut self) {
        if self.shutdown_done {
            return;
        }
        self.shutdown_done = true;
        if let Some(mut child) = self.parec.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        if let Some(mut child) = self.pacat.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        for module in self.modules.drain(..).rev() {
            let _ = Command::new("pactl")
                .args(["unload-module", &module])
                .output();
        }
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
    }
}

impl Drop for PulseBackend {
    fn drop(&mut self) {
        self.shutdown();
    }
}

pub struct NullBackend {
    names: DeviceNames,
    capture_rx: Option<mpsc::Receiver<Vec<i16>>>,
    playback_tx: Option<mpsc::Sender<Vec<i16>>>,
    drain: Option<JoinHandle<()>>,
    split_done: bool,
}

impl NullBackend {
    pub fn new(device: &str) -> Self {
        let base = sanitize(device);
        let (playback_tx, playback_rx) = mpsc::channel::<Vec<i16>>(64);
        let (capture_tx, capture_rx) = mpsc::channel::<Vec<i16>>(64);
        drop(capture_tx);
        let drain = std::thread::spawn(move || {
            let mut playback_rx = playback_rx;
            while playback_rx.blocking_recv().is_some() {}
        });
        Self {
            names: DeviceNames {
                sink: base.clone(),
                source: format!("{base}_Mic"),
                backend: "null",
            },
            capture_rx: Some(capture_rx),
            playback_tx: Some(playback_tx),
            drain: Some(drain),
            split_done: false,
        }
    }
}

impl AudioBackend for NullBackend {
    fn names(&self) -> DeviceNames {
        self.names.clone()
    }

    fn split(&mut self) -> Result<AudioChannels> {
        if self.split_done {
            bail!("el backend ya fue dividido");
        }
        self.split_done = true;
        let capture = self.capture_rx.take().context("captura ya consumida")?;
        let playback = self
            .playback_tx
            .take()
            .context("reproducción ya consumida")?;
        Ok((capture, playback))
    }

    fn shutdown(&mut self) {
        if let Some(drain) = self.drain.take() {
            drop(self.playback_tx.take());
            let _ = drain.join();
        }
    }
}

impl Drop for NullBackend {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Native PipeWire backend: registers two virtual nodes (`Audio/Sink` and
/// `Audio/Source`) and bridges them to lock-free sample rings.
pub struct PipewireBackend {
    names: DeviceNames,
    shutdown: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    capture_consumer: Option<rtrb::Consumer<f32>>,
    playback_producer: Option<rtrb::Producer<f32>>,
    bridge_threads: Vec<JoinHandle<()>>,
    split_done: bool,
    shutdown_done: bool,
}

impl PipewireBackend {
    pub fn create(device: &str) -> Result<Self> {
        let base = sanitize(device);
        let sink = base.clone();
        let source = format!("{base}_Mic");
        let (capture_producer, capture_consumer) = rtrb::RingBuffer::<f32>::new(FRAME_SAMPLES * 64);
        let (playback_producer, playback_consumer) =
            rtrb::RingBuffer::<f32>::new(FRAME_SAMPLES * 64);
        let shutdown = Arc::new(AtomicBool::new(false));
        let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel::<Result<(), String>>(1);

        let thread_shutdown = shutdown.clone();
        let thread_sink = sink.clone();
        let thread_source = source.clone();
        let thread = std::thread::spawn(move || {
            if let Err(error) = pipewire_main(
                &thread_sink,
                &thread_source,
                capture_producer,
                playback_consumer,
                thread_shutdown,
                ready_tx.clone(),
            ) {
                let _ = ready_tx.send(Err(error));
            }
        });

        match ready_rx.recv_timeout(Duration::from_secs(3)) {
            Ok(Ok(())) => Ok(Self {
                names: DeviceNames {
                    sink,
                    source,
                    backend: "pipewire",
                },
                shutdown,
                thread: Some(thread),
                capture_consumer: Some(capture_consumer),
                playback_producer: Some(playback_producer),
                bridge_threads: Vec::new(),
                split_done: false,
                shutdown_done: false,
            }),
            Ok(Err(error)) => {
                shutdown.store(true, Ordering::Relaxed);
                let _ = thread.join();
                bail!("PipeWire no disponible: {error}");
            }
            Err(_) => {
                shutdown.store(true, Ordering::Relaxed);
                let _ = thread.join();
                bail!("PipeWire no respondió al crear los nodos");
            }
        }
    }
}

impl AudioBackend for PipewireBackend {
    fn names(&self) -> DeviceNames {
        self.names.clone()
    }

    fn split(&mut self) -> Result<AudioChannels> {
        if self.split_done {
            bail!("el backend ya fue dividido");
        }
        self.split_done = true;

        let (capture_tx, capture_rx) = mpsc::channel::<Vec<i16>>(64);
        let (playback_tx, mut playback_rx) = mpsc::channel::<Vec<i16>>(64);

        let mut consumer = self
            .capture_consumer
            .take()
            .context("captura ya consumida")?;
        let capture_shutdown = self.shutdown.clone();
        let capture_thread = std::thread::spawn(move || {
            let mut frame = Vec::with_capacity(FRAME_SAMPLES);
            while !capture_shutdown.load(Ordering::Relaxed) {
                match consumer.pop() {
                    Ok(sample) => {
                        frame.push((sample.clamp(-1.0, 1.0) * 32767.0) as i16);
                        if frame.len() == FRAME_SAMPLES {
                            let _ = capture_tx.try_send(std::mem::take(&mut frame));
                            frame = Vec::with_capacity(FRAME_SAMPLES);
                        }
                    }
                    Err(_) => std::thread::sleep(Duration::from_millis(2)),
                }
            }
        });

        let mut producer = self
            .playback_producer
            .take()
            .context("reproducción ya consumida")?;
        let playback_shutdown = self.shutdown.clone();
        let playback_thread = std::thread::spawn(move || {
            while !playback_shutdown.load(Ordering::Relaxed) {
                match playback_rx.try_recv() {
                    Ok(samples) => {
                        for sample in samples {
                            if producer.push(sample as f32 / 32768.0).is_err() {
                                break;
                            }
                        }
                    }
                    Err(TryRecvError::Empty) => std::thread::sleep(Duration::from_millis(2)),
                    Err(TryRecvError::Disconnected) => break,
                }
            }
        });

        self.bridge_threads.push(capture_thread);
        self.bridge_threads.push(playback_thread);
        Ok((capture_rx, playback_tx))
    }

    fn shutdown(&mut self) {
        if self.shutdown_done {
            return;
        }
        self.shutdown_done = true;
        self.shutdown.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        for thread in self.bridge_threads.drain(..) {
            let _ = thread.join();
        }
    }
}

impl Drop for PipewireBackend {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn pipewire_main(
    sink_name: &str,
    source_name: &str,
    capture: rtrb::Producer<f32>,
    playback: rtrb::Consumer<f32>,
    shutdown: Arc<AtomicBool>,
    ready: std::sync::mpsc::SyncSender<Result<(), String>>,
) -> Result<(), String> {
    pw::init();
    let mainloop = pw::main_loop::MainLoopRc::new(None).map_err(|error| error.to_string())?;
    let context =
        pw::context::ContextRc::new(&mainloop, None).map_err(|error| error.to_string())?;
    let core = context
        .connect_rc(None)
        .map_err(|error| error.to_string())?;

    let sink_stream = pw::stream::StreamBox::new(
        &core,
        sink_name,
        properties! {
            *pw::keys::MEDIA_TYPE => "Audio",
            *pw::keys::MEDIA_CATEGORY => "Capture",
            *pw::keys::MEDIA_CLASS => "Audio/Sink",
            *pw::keys::NODE_NAME => sink_name,
            *pw::keys::NODE_DESCRIPTION => sink_name,
            *pw::keys::NODE_VIRTUAL => "true",
            *pw::keys::AUDIO_CHANNELS => "1",
        },
    )
    .map_err(|error| error.to_string())?;

    let sink_listener = sink_stream
        .add_local_listener_with_user_data(capture)
        .process(|stream, producer: &mut rtrb::Producer<f32>| {
            if let Some(mut buffer) = stream.dequeue_buffer() {
                for data in buffer.datas_mut().iter_mut() {
                    let chunk = data.chunk();
                    let offset = chunk.offset() as usize;
                    let size = chunk.size() as usize;
                    if let Some(slice) = data.data() {
                        let end = (offset + size).min(slice.len());
                        let mut index = offset;
                        while index + 4 <= end {
                            let sample =
                                f32::from_le_bytes(slice[index..index + 4].try_into().unwrap());
                            let _ = producer.push(sample);
                            index += 4;
                        }
                    }
                }
            }
        })
        .register()
        .map_err(|error| error.to_string())?;

    let source_stream = pw::stream::StreamBox::new(
        &core,
        source_name,
        properties! {
            *pw::keys::MEDIA_TYPE => "Audio",
            *pw::keys::MEDIA_CATEGORY => "Playback",
            *pw::keys::MEDIA_CLASS => "Audio/Source",
            *pw::keys::NODE_NAME => source_name,
            *pw::keys::NODE_DESCRIPTION => source_name,
            *pw::keys::NODE_VIRTUAL => "true",
            *pw::keys::AUDIO_CHANNELS => "1",
        },
    )
    .map_err(|error| error.to_string())?;

    let source_listener = source_stream
        .add_local_listener_with_user_data(playback)
        .process(|stream, consumer: &mut rtrb::Consumer<f32>| {
            if let Some(mut buffer) = stream.dequeue_buffer() {
                let datas = buffer.datas_mut();
                if datas.is_empty() {
                    return;
                }
                let data = &mut datas[0];
                let frames = data.data().map(|slice| slice.len() / 4).unwrap_or(0);
                if let Some(slice) = data.data() {
                    for frame in 0..frames {
                        let sample = consumer.pop().unwrap_or(0.0);
                        slice[frame * 4..frame * 4 + 4].copy_from_slice(&sample.to_le_bytes());
                    }
                }
                let chunk = data.chunk_mut();
                *chunk.offset_mut() = 0;
                *chunk.stride_mut() = 4;
                *chunk.size_mut() = (frames * 4) as u32;
            }
        })
        .register()
        .map_err(|error| error.to_string())?;

    let sink_values = audio_format_params();
    let mut sink_params = [Pod::from_bytes(&sink_values).expect("formato de audio inválido")];
    sink_stream
        .connect(
            spa::utils::Direction::Input,
            None,
            pw::stream::StreamFlags::MAP_BUFFERS | pw::stream::StreamFlags::RT_PROCESS,
            &mut sink_params,
        )
        .map_err(|error| error.to_string())?;

    let source_values = audio_format_params();
    let mut source_params = [Pod::from_bytes(&source_values).expect("formato de audio inválido")];
    source_stream
        .connect(
            spa::utils::Direction::Output,
            None,
            pw::stream::StreamFlags::MAP_BUFFERS | pw::stream::StreamFlags::RT_PROCESS,
            &mut source_params,
        )
        .map_err(|error| error.to_string())?;

    let _ = ready.send(Ok(()));
    while !shutdown.load(Ordering::Relaxed) {
        mainloop
            .loop_()
            .iterate(pw::loop_::Timeout::Finite(Duration::from_millis(100)));
    }
    drop(sink_listener);
    drop(source_listener);
    drop(sink_stream);
    drop(source_stream);
    Ok(())
}

fn audio_format_params() -> Vec<u8> {
    let mut info = spa::param::audio::AudioInfoRaw::new();
    info.set_format(spa::param::audio::AudioFormat::F32LE);
    info.set_rate(SAMPLE_RATE);
    info.set_channels(1);
    let object = spa::pod::Object {
        type_: spa::utils::SpaTypes::ObjectParamFormat.as_raw(),
        id: spa::param::ParamType::EnumFormat.as_raw(),
        properties: info.into(),
    };
    spa::pod::serialize::PodSerializer::serialize(
        std::io::Cursor::new(Vec::new()),
        &spa::pod::Value::Object(object),
    )
    .expect("serializar formato de audio")
    .0
    .into_inner()
}

fn run_pactl(args: &[&str]) -> Result<String> {
    let output = Command::new("pactl")
        .args(args)
        .output()
        .context("no se pudo ejecutar pactl")?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!("pactl {} falló: {}", args.join(" "), stderr.trim());
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

fn unload_residuals(names: &[&str]) {
    let Ok(output) = Command::new("pactl").args(["list", "modules"]).output() else {
        return;
    };
    let text = String::from_utf8_lossy(&output.stdout);
    let mut current: Option<String> = None;
    let mut stale = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("Module #") {
            current = Some(
                rest.split_whitespace()
                    .next()
                    .unwrap_or_default()
                    .to_string(),
            );
        } else if trimmed.starts_with("Argument:")
            && names.iter().any(|name| trimmed.contains(name))
        {
            if let Some(id) = &current {
                stale.push(id.clone());
            }
        }
    }
    for id in stale {
        let _ = Command::new("pactl").args(["unload-module", &id]).output();
    }
}

/// Default sample rate exposed to applications.
pub const DEVICE_RATE: u32 = SAMPLE_RATE;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_device_names() {
        assert_eq!(sanitize("Virtual Ether"), "Virtual_Ether");
        assert_eq!(sanitize(""), "VirtualEther");
        assert_eq!(sanitize("a/b:c"), "a_b_c");
    }

    #[test]
    #[ignore = "requiere una sesión PipeWire activa"]
    fn pipewire_backend_creates_and_removes_nodes() {
        let mut backend = PipewireBackend::create("VETest").expect("PipeWire disponible");
        assert_eq!(backend.names().backend, "pipewire");
        std::thread::sleep(Duration::from_millis(300));
        let sinks = Command::new("pactl")
            .args(["list", "short", "sinks"])
            .output()
            .expect("pactl");
        assert!(String::from_utf8_lossy(&sinks.stdout).contains("VETest"));

        backend.shutdown();
        std::thread::sleep(Duration::from_millis(300));
        let sinks = Command::new("pactl")
            .args(["list", "short", "sinks"])
            .output()
            .expect("pactl");
        assert!(!String::from_utf8_lossy(&sinks.stdout).contains("VETest"));
    }
}
