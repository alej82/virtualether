//! UDP server: handshake, roster, tick-based mixing and delivery.

use std::collections::{BTreeMap, HashMap};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use ether_proto::{
    AudioFrame, ChannelInfo, JoinAck, JoinNack, Message, Roster, StatusResponse, FRAME_MS,
    FRAME_SAMPLES, SAMPLE_RATE,
};
use tokio::net::UdpSocket;
use tokio::sync::{mpsc, oneshot};
use tracing::{debug, info, warn};

use crate::config::ServerConfig;
use crate::mixer::ChannelBus;

pub struct ServerHandle {
    pub addr: SocketAddr,
    join: Option<tokio::task::JoinHandle<()>>,
    shutdown: Option<oneshot::Sender<()>>,
}

impl ServerHandle {
    pub async fn shutdown(mut self) {
        if let Some(sender) = self.shutdown.take() {
            let _ = sender.send(());
        }
        if let Some(join) = self.join.take() {
            let _ = join.await;
        }
    }
}

impl Drop for ServerHandle {
    fn drop(&mut self) {
        if let Some(sender) = self.shutdown.take() {
            let _ = sender.send(());
        }
        if let Some(join) = self.join.take() {
            join.abort();
        }
    }
}

enum Event {
    Datagram(SocketAddr, Vec<u8>),
    Tick,
    Expire,
    Shutdown,
}

struct Session {
    addr: SocketAddr,
    channel: String,
    #[allow(dead_code)]
    name: String,
    #[allow(dead_code)]
    monitor: bool,
    last_seen: Instant,
    seq: u32,
}

struct State {
    socket: Arc<UdpSocket>,
    config: ServerConfig,
    channels: BTreeMap<String, ChannelBus>,
    sessions: HashMap<u16, Session>,
    by_addr: HashMap<SocketAddr, u16>,
    next_id: u16,
    tick_count: u64,
}

pub async fn spawn(config: ServerConfig) -> Result<ServerHandle> {
    let config = config.validate()?;
    let socket = UdpSocket::bind(&config.bind)
        .await
        .with_context(|| format!("no se pudo abrir {}", config.bind))?;
    let addr = socket.local_addr()?;
    let socket = Arc::new(socket);

    let mut channels = BTreeMap::new();
    for (name, channel_config) in &config.channels {
        channels.insert(
            name.clone(),
            ChannelBus::new(name, channel_config, &config)?,
        );
    }

    let (events_tx, events_rx) = mpsc::channel(4096);
    let (shutdown_tx, shutdown_rx) = oneshot::channel();

    {
        let socket = socket.clone();
        let events = events_tx.clone();
        tokio::spawn(async move {
            let mut buffer = [0u8; 2048];
            loop {
                match socket.recv_from(&mut buffer).await {
                    Ok((len, from)) => {
                        if events
                            .try_send(Event::Datagram(from, buffer[..len].to_vec()))
                            .is_err()
                        {
                            debug!("cola de eventos llena; datagrama descartado");
                        }
                    }
                    Err(error) => {
                        warn!("error de recepción UDP: {error}");
                        break;
                    }
                }
            }
        });
    }

    {
        let events = events_tx.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_millis(FRAME_MS as u64));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                interval.tick().await;
                let _ = events.try_send(Event::Tick);
            }
        });
    }

    {
        let events = events_tx.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(1));
            loop {
                interval.tick().await;
                let _ = events.try_send(Event::Expire);
            }
        });
    }

    {
        let events = events_tx.clone();
        tokio::spawn(async move {
            let _ = shutdown_rx.await;
            let _ = events.send(Event::Shutdown).await;
        });
    }

    let join = tokio::spawn(async move {
        let mut state = State {
            socket,
            config,
            channels,
            sessions: HashMap::new(),
            by_addr: HashMap::new(),
            next_id: 0,
            tick_count: 0,
        };
        state.run(events_rx).await;
    });

    info!(%addr, "servidor escuchando");
    Ok(ServerHandle {
        addr,
        join: Some(join),
        shutdown: Some(shutdown_tx),
    })
}

pub async fn run(config: ServerConfig) -> Result<()> {
    let handle = spawn(config).await?;
    info!(addr = %handle.addr, "servidor en marcha; Ctrl-C para detener");
    tokio::signal::ctrl_c()
        .await
        .context("no se pudo esperar Ctrl-C")?;
    handle.shutdown().await;
    Ok(())
}

impl State {
    async fn run(&mut self, mut events: mpsc::Receiver<Event>) {
        while let Some(event) = events.recv().await {
            match event {
                Event::Datagram(from, data) => self.handle_datagram(from, &data).await,
                Event::Tick => self.tick().await,
                Event::Expire => self.expire().await,
                Event::Shutdown => break,
            }
        }
        for channel in self.channels.values_mut() {
            if let Err(error) = channel.shutdown() {
                warn!("no se pudo finalizar un grabador: {error}");
            }
        }
    }

    async fn handle_datagram(&mut self, from: SocketAddr, data: &[u8]) {
        let message = match Message::decode(data) {
            Ok(message) => message,
            Err(error) => {
                debug!(%from, "datagrama inválido: {error}");
                return;
            }
        };
        match message {
            Message::Join(join) => self.handle_join(from, join).await,
            Message::Audio(frame) => self.handle_audio(from, frame),
            Message::Leave => self.handle_leave(from).await,
            Message::Keepalive => self.touch(from),
            Message::StatusRequest(request) => self.handle_status(from, request.token).await,
            other => debug!(%from, "mensaje no esperado: {:?}", other.msg_type()),
        }
    }

    async fn handle_join(&mut self, from: SocketAddr, join: ether_proto::Join) {
        if !tokens_match(&join.token, &self.config.token) {
            self.nack(from, 1, "token inválido".to_string()).await;
            return;
        }
        if !self.channels.contains_key(&join.channel) {
            let available = self.channels.keys().cloned().collect::<Vec<_>>().join(", ");
            self.nack(
                from,
                2,
                format!(
                    "canal desconocido: {} (disponibles: {available})",
                    join.channel
                ),
            )
            .await;
            return;
        }
        if join.sample_rate != SAMPLE_RATE || join.channels != 1 || join.format != 0 {
            self.nack(
                from,
                3,
                "formato no soportado: se espera PCM s16 mono 48 kHz".to_string(),
            )
            .await;
            return;
        }

        if let Some(old) = self.by_addr.remove(&from) {
            self.remove_session(old).await;
        }

        let id = self.next_session_id();
        if let Some(channel) = self.channels.get_mut(&join.channel) {
            channel.add_station(id, &join.station, join.monitor);
        }
        self.sessions.insert(
            id,
            Session {
                addr: from,
                channel: join.channel.clone(),
                name: join.station.clone(),
                monitor: join.monitor,
                last_seen: Instant::now(),
                seq: 0,
            },
        );
        self.by_addr.insert(from, id);

        self.send(
            from,
            &Message::JoinAck(JoinAck {
                session: id,
                channel: join.channel.clone(),
                sample_rate: SAMPLE_RATE,
                frame_samples: FRAME_SAMPLES as u16,
                flags: 0,
            }),
        )
        .await;
        self.broadcast_roster(&join.channel).await;
        info!(%from, session = id, canal = %join.channel, estacion = %join.station, "estación unida");
    }

    fn handle_audio(&mut self, from: SocketAddr, frame: AudioFrame) {
        let Some(&id) = self.by_addr.get(&from) else {
            return;
        };
        if frame.session != 0 && frame.session != id {
            return;
        }
        let channel = match self.sessions.get(&id) {
            Some(session) => session.channel.clone(),
            None => return,
        };
        if let Some(session) = self.sessions.get_mut(&id) {
            session.last_seen = Instant::now();
        }
        if let Some(channel) = self.channels.get_mut(&channel) {
            channel.feed(id, frame.seq, frame.timestamp, &frame.payload);
        }
    }

    async fn handle_leave(&mut self, from: SocketAddr) {
        if let Some(id) = self.by_addr.remove(&from) {
            self.remove_session(id).await;
        }
    }

    fn touch(&mut self, from: SocketAddr) {
        if let Some(&id) = self.by_addr.get(&from) {
            if let Some(session) = self.sessions.get_mut(&id) {
                session.last_seen = Instant::now();
            }
        }
    }

    async fn handle_status(&mut self, from: SocketAddr, token: String) {
        if !tokens_match(&token, &self.config.token) {
            self.send(
                from,
                &Message::JoinNack(JoinNack {
                    code: 1,
                    message: "token inválido".into(),
                }),
            )
            .await;
            return;
        }
        let channels: Vec<ChannelInfo> = self
            .channels
            .values()
            .map(|channel| channel.roster())
            .collect();
        self.send(from, &Message::StatusResponse(StatusResponse { channels }))
            .await;
    }

    async fn tick(&mut self) {
        let now = Instant::now();
        let mut frames = Vec::new();
        for channel in self.channels.values_mut() {
            frames.extend(channel.tick(now));
        }
        let timestamp = self.tick_count * FRAME_SAMPLES as u64;
        self.tick_count = self.tick_count.wrapping_add(1);
        for (id, payload) in frames {
            let Some(session) = self.sessions.get_mut(&id) else {
                continue;
            };
            let frame = Message::Audio(AudioFrame {
                session: id,
                seq: session.seq,
                timestamp,
                payload,
            });
            session.seq = session.seq.wrapping_add(1);
            if let Ok(bytes) = frame.encode() {
                let _ = self.socket.send_to(&bytes, session.addr).await;
            }
        }
    }

    async fn expire(&mut self) {
        let timeout = Duration::from_millis(self.config.timeout_ms);
        let now = Instant::now();
        let expired: Vec<u16> = self
            .sessions
            .iter()
            .filter(|(_, session)| now.saturating_duration_since(session.last_seen) > timeout)
            .map(|(id, _)| *id)
            .collect();
        for id in expired {
            warn!(session = id, "estación expirada por inactividad");
            self.remove_session(id).await;
        }
    }

    async fn remove_session(&mut self, id: u16) {
        let Some(session) = self.sessions.remove(&id) else {
            return;
        };
        self.by_addr.remove(&session.addr);
        if let Some(channel) = self.channels.get_mut(&session.channel) {
            channel.remove_station(id);
        }
        self.broadcast_roster(&session.channel).await;
        info!(session = id, canal = %session.channel, "estación retirada");
    }

    async fn broadcast_roster(&mut self, channel_name: &str) {
        let Some(channel) = self.channels.get(channel_name) else {
            return;
        };
        let roster = Message::Roster(Roster {
            channel: channel_name.to_string(),
            stations: channel.roster().stations,
        });
        let Ok(bytes) = roster.encode() else {
            return;
        };
        for session in self
            .sessions
            .values()
            .filter(|session| session.channel == channel_name)
        {
            let _ = self.socket.send_to(&bytes, session.addr).await;
        }
    }

    async fn send(&self, addr: SocketAddr, message: &Message) {
        match message.encode() {
            Ok(bytes) => {
                if let Err(error) = self.socket.send_to(&bytes, addr).await {
                    debug!(%addr, "no se pudo enviar: {error}");
                }
            }
            Err(error) => warn!(%addr, "no se pudo codificar la respuesta: {error}"),
        }
    }

    async fn nack(&self, addr: SocketAddr, code: u8, message: String) {
        self.send(addr, &Message::JoinNack(JoinNack { code, message }))
            .await;
    }

    fn next_session_id(&mut self) -> u16 {
        loop {
            self.next_id = self.next_id.wrapping_add(1);
            if self.next_id != 0 && !self.sessions.contains_key(&self.next_id) {
                return self.next_id;
            }
        }
    }
}

fn tokens_match(candidate: &str, expected: &str) -> bool {
    let (candidate, expected) = (candidate.as_bytes(), expected.as_bytes());
    let mut difference = (candidate.len() ^ expected.len()) as u8;
    for (a, b) in candidate.iter().zip(expected.iter()) {
        difference |= a ^ b;
    }
    difference == 0
}

#[cfg(test)]
mod tests {
    use super::tokens_match;

    #[test]
    fn token_comparison() {
        assert!(tokens_match("secreto", "secreto"));
        assert!(!tokens_match("secreto", "secreta"));
        assert!(!tokens_match("secreto", "secreto2"));
        assert!(!tokens_match("", "secreto"));
    }
}
