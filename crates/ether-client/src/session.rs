//! Client session: handshake, audio exchange, keepalive, reconnection and
//! recording.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use ether_proto::{
    AudioFrame, ChannelInfo, Join, Message, StatusRequest, FRAME_SAMPLES, SAMPLE_RATE,
};
use tokio::net::UdpSocket;
use tokio::sync::mpsc;
use tokio::time::{interval, timeout, MissedTickBehavior};
use tracing::{info, warn};

use crate::audio::{AudioBackend, NullBackend, PipewireBackend, PulseBackend};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackendKind {
    Auto,
    Pipewire,
    Pulse,
    Null,
}

#[derive(Debug, Clone)]
pub struct ClientConfig {
    pub server: SocketAddr,
    pub channel: String,
    pub station: String,
    pub token: String,
    pub monitor: bool,
    pub device: String,
    pub backend: BackendKind,
}

#[derive(Debug, Clone)]
pub struct SessionOptions {
    pub server: SocketAddr,
    pub channel: String,
    pub station: String,
    pub token: String,
    pub monitor: bool,
}

pub async fn join(config: ClientConfig) -> Result<()> {
    let mut backend: Box<dyn AudioBackend> = match config.backend {
        BackendKind::Auto => match PipewireBackend::create(&config.device) {
            Ok(backend) => Box::new(backend),
            Err(pipewire_error) => {
                warn!("PipeWire nativo no disponible: {pipewire_error}; probando PulseAudio");
                match PulseBackend::create(&config.device) {
                    Ok(backend) => Box::new(backend),
                    Err(pulse_error) => {
                        warn!("PulseAudio no disponible: {pulse_error}; usando backend null");
                        Box::new(NullBackend::new(&config.device))
                    }
                }
            }
        },
        BackendKind::Pipewire => Box::new(PipewireBackend::create(&config.device)?),
        BackendKind::Pulse => Box::new(PulseBackend::create(&config.device)?),
        BackendKind::Null => Box::new(NullBackend::new(&config.device)),
    };
    let names = backend.names();
    println!("backend: {}", names.backend);
    println!("sink:    {}", names.sink);
    println!("source:  {}", names.source);
    println!("channel: {}  station: {}", config.channel, config.station);

    let (capture, playback) = backend.split()?;
    let options = SessionOptions {
        server: config.server,
        channel: config.channel,
        station: config.station,
        token: config.token,
        monitor: config.monitor,
    };
    let result = run_audio(options, capture, playback).await;
    backend.shutdown();
    result
}

async fn handshake(socket: &UdpSocket, options: &SessionOptions) -> Result<u16> {
    let message = Message::Join(Join {
        channel: options.channel.clone(),
        station: options.station.clone(),
        token: options.token.clone(),
        sample_rate: SAMPLE_RATE,
        channels: 1,
        format: 0,
        monitor: options.monitor,
    });
    let bytes = message.encode()?;
    for _ in 0..3 {
        socket.send_to(&bytes, options.server).await?;
        let mut buffer = [0u8; 2048];
        while let Ok(Ok((len, _))) =
            timeout(Duration::from_millis(800), socket.recv_from(&mut buffer)).await
        {
            match Message::decode(&buffer[..len])? {
                Message::JoinAck(ack) => return Ok(ack.session),
                Message::JoinNack(nack) => {
                    bail!("join rechazado ({}): {}", nack.code, nack.message)
                }
                _ => continue,
            }
        }
    }
    bail!("no se pudo conectar con {}", options.server)
}

pub async fn run_audio(
    options: SessionOptions,
    mut capture: mpsc::Receiver<Vec<i16>>,
    playback: mpsc::Sender<Vec<i16>>,
) -> Result<()> {
    let socket = UdpSocket::bind("0.0.0.0:0")
        .await
        .context("no se pudo abrir el socket del cliente")?;
    let mut session = handshake(&socket, &options).await?;
    info!(session, canal = %options.channel, "conectado");

    let mut seq = 0u32;
    let mut timestamp = 0u64;
    let mut last_rx = Instant::now();
    let mut ticker = interval(Duration::from_millis(ether_proto::FRAME_MS as u64));
    ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut keepalive = interval(Duration::from_secs(1));
    let mut buffer = [0u8; 2048];
    let ctrl_c = tokio::signal::ctrl_c();
    tokio::pin!(ctrl_c);

    loop {
        tokio::select! {
            _ = &mut ctrl_c => {
                let _ = socket.send_to(&Message::Leave.encode()?, options.server).await;
                break;
            }
            _ = ticker.tick() => {
                let mut payload = match capture.try_recv() {
                    Ok(payload) => payload,
                    Err(_) => vec![0i16; FRAME_SAMPLES],
                };
                payload.resize(FRAME_SAMPLES, 0);
                payload.truncate(FRAME_SAMPLES);
                let frame = Message::Audio(AudioFrame { session, seq, timestamp, payload });
                socket.send_to(&frame.encode()?, options.server).await?;
                seq = seq.wrapping_add(1);
                timestamp = timestamp.wrapping_add(FRAME_SAMPLES as u64);

                if last_rx.elapsed() > Duration::from_secs(3) {
                    warn!("sin audio del servidor; reintentando conexión");
                    match handshake(&socket, &options).await {
                        Ok(id) => {
                            session = id;
                            last_rx = Instant::now();
                            info!(session = id, "reconectado");
                        }
                        Err(error) => warn!("reconexión fallida: {error:#}"),
                    }
                }
            }
            _ = keepalive.tick() => {
                let _ = socket.send_to(&Message::Keepalive.encode()?, options.server).await;
            }
            result = socket.recv_from(&mut buffer) => {
                if let Ok((len, _)) = result {
                    if let Ok(message) = Message::decode(&buffer[..len]) {
                        match message {
                            Message::Audio(frame) if frame.session == session => {
                                last_rx = Instant::now();
                                let _ = playback.try_send(frame.payload);
                            }
                            Message::Roster(roster) => {
                                info!(canal = %roster.channel, estaciones = roster.stations.len(), "roster actualizado");
                            }
                            Message::JoinNack(nack) => warn!("servidor: {}", nack.message),
                            _ => {}
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

pub async fn record(options: SessionOptions, out: PathBuf) -> Result<()> {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: SAMPLE_RATE,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    // Fail before joining if the output path is not writable.
    let mut writer = hound::WavWriter::create(&out, spec)
        .with_context(|| format!("no se pudo crear {}", out.display()))?;

    let socket = UdpSocket::bind("0.0.0.0:0")
        .await
        .context("no se pudo abrir el socket del cliente")?;
    let mut session = handshake(&socket, &options).await?;
    println!("recording channel {} to {}", options.channel, out.display());

    let mut last_rx = Instant::now();
    let mut keepalive = interval(Duration::from_secs(1));
    let mut buffer = [0u8; 2048];
    let ctrl_c = tokio::signal::ctrl_c();
    tokio::pin!(ctrl_c);

    loop {
        tokio::select! {
            _ = &mut ctrl_c => break,
            _ = keepalive.tick() => {
                let _ = socket.send_to(&Message::Keepalive.encode()?, options.server).await;
                if last_rx.elapsed() > Duration::from_secs(3) {
                    warn!("sin audio del servidor; reintentando conexión");
                    match handshake(&socket, &options).await {
                        Ok(id) => {
                            session = id;
                            last_rx = Instant::now();
                        }
                        Err(error) => warn!("reconexión fallida: {error:#}"),
                    }
                }
            }
            result = socket.recv_from(&mut buffer) => {
                if let Ok((len, _)) = result {
                    match Message::decode(&buffer[..len]) {
                        Ok(Message::Audio(frame)) if frame.session == session => {
                            last_rx = Instant::now();
                            for sample in frame.payload {
                                writer.write_sample(sample)?;
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    writer.finalize().context("no se pudo finalizar el WAV")?;
    println!("recording finished: {}", out.display());
    Ok(())
}

pub async fn status(server: SocketAddr, token: &str) -> Result<Vec<ChannelInfo>> {
    let socket = UdpSocket::bind("0.0.0.0:0").await?;
    let message = Message::StatusRequest(StatusRequest {
        token: token.to_string(),
    });
    let bytes = message.encode()?;
    for _ in 0..3 {
        socket.send_to(&bytes, server).await?;
        let mut buffer = [0u8; 2048];
        match timeout(Duration::from_millis(700), socket.recv_from(&mut buffer)).await {
            Ok(Ok((len, _))) => match Message::decode(&buffer[..len])? {
                Message::StatusResponse(response) => return Ok(response.channels),
                Message::JoinNack(nack) => bail!("status rechazado: {}", nack.message),
                _ => continue,
            },
            _ => continue,
        }
    }
    bail!("el servidor {} no respondió", server)
}

pub async fn resolve(server: &str) -> Result<SocketAddr> {
    if let Ok(address) = server.parse::<SocketAddr>() {
        return Ok(address);
    }
    let mut addresses = tokio::net::lookup_host(server)
        .await
        .with_context(|| format!("no se pudo resolver {server}"))?;
    addresses
        .next()
        .with_context(|| format!("{server} no resolvió a ninguna dirección"))
}
