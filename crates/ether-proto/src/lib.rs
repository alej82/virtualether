//! Wire protocol shared by the VirtualEther server and clients.
//!
//! All messages are little-endian and start with an 8-byte header:
//!
//! ```text
//! magic:u16  version:u8  type:u8  session:u16  flags:u8  reserved:u8
//! ```
//!
//! Audio messages append `seq:u32  timestamp:u64` followed by exactly
//! [`FRAME_BYTES`] bytes of PCM s16 mono 48 kHz (10 ms).

use std::collections::VecDeque;

use thiserror::Error;

pub const MAGIC: u16 = 0x4554;
pub const VERSION: u8 = 1;
pub const SAMPLE_RATE: u32 = 48_000;
pub const FRAME_MS: u32 = 10;
pub const FRAME_SAMPLES: usize = 480;
pub const FRAME_BYTES: usize = FRAME_SAMPLES * 2;
pub const MAX_DATAGRAM: usize = 1280;
pub const MAX_NAME: usize = 32;
pub const MAX_TOKEN: usize = 64;
pub const MAX_MESSAGE: usize = 200;
pub const HEADER_LEN: usize = 8;
pub const AUDIO_HEADER_LEN: usize = HEADER_LEN + 12;

pub const FLAG_MONITOR: u8 = 0x01;
pub const FLAG_TX: u8 = 0x02;
pub const FLAG_BUSY: u8 = 0x04;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum MsgType {
    Join = 1,
    JoinAck = 2,
    JoinNack = 3,
    Audio = 4,
    Leave = 5,
    Keepalive = 6,
    StatusRequest = 7,
    StatusResponse = 8,
    Roster = 9,
    ErrorMessage = 10,
}

impl TryFrom<u8> for MsgType {
    type Error = ProtoError;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        Ok(match value {
            1 => MsgType::Join,
            2 => MsgType::JoinAck,
            3 => MsgType::JoinNack,
            4 => MsgType::Audio,
            5 => MsgType::Leave,
            6 => MsgType::Keepalive,
            7 => MsgType::StatusRequest,
            8 => MsgType::StatusResponse,
            9 => MsgType::Roster,
            10 => MsgType::ErrorMessage,
            other => return Err(ProtoError::UnknownType(other)),
        })
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ProtoError {
    #[error("datagrama demasiado corto: {0} bytes")]
    TooShort(usize),
    #[error("magic inválido: 0x{0:04x}")]
    BadMagic(u16),
    #[error("versión de protocolo no soportada: {0} (esperada {VERSION})")]
    BadVersion(u8),
    #[error("tipo de mensaje desconocido: {0}")]
    UnknownType(u8),
    #[error("longitud inválida para {0}: {1} bytes")]
    BadLength(&'static str, usize),
    #[error("nombre demasiado largo (máximo {MAX_NAME} bytes)")]
    NameTooLong,
    #[error("token demasiado largo (máximo {MAX_TOKEN} bytes)")]
    TokenTooLong,
    #[error("mensaje demasiado largo (máximo {MAX_MESSAGE} bytes)")]
    MessageTooLong,
    #[error("texto no válido en UTF-8")]
    BadUtf8,
    #[error("campo inválido: {0}")]
    Invalid(&'static str),
    #[error("datagrama de {0} bytes excede el MTU de {MAX_DATAGRAM}")]
    TooLarge(usize),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Header {
    pub msg_type: MsgType,
    pub session: u16,
    pub flags: u8,
}

impl Header {
    pub fn new(msg_type: MsgType, session: u16, flags: u8) -> Self {
        Self {
            msg_type,
            session,
            flags,
        }
    }

    fn write(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&MAGIC.to_le_bytes());
        out.push(VERSION);
        out.push(self.msg_type as u8);
        out.extend_from_slice(&self.session.to_le_bytes());
        out.push(self.flags);
        out.push(0);
    }

    fn parse(buf: &[u8]) -> Result<Self, ProtoError> {
        if buf.len() < HEADER_LEN {
            return Err(ProtoError::TooShort(buf.len()));
        }
        let magic = u16::from_le_bytes([buf[0], buf[1]]);
        if magic != MAGIC {
            return Err(ProtoError::BadMagic(magic));
        }
        let version = buf[2];
        if version != VERSION {
            return Err(ProtoError::BadVersion(version));
        }
        let msg_type = MsgType::try_from(buf[3])?;
        let session = u16::from_le_bytes([buf[4], buf[5]]);
        let flags = buf[6];
        Ok(Self {
            msg_type,
            session,
            flags,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Join {
    pub channel: String,
    pub station: String,
    pub token: String,
    pub sample_rate: u32,
    pub channels: u8,
    pub format: u8,
    pub monitor: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoinAck {
    pub session: u16,
    pub channel: String,
    pub sample_rate: u32,
    pub frame_samples: u16,
    pub flags: u8,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoinNack {
    pub code: u8,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioFrame {
    pub session: u16,
    pub seq: u32,
    pub timestamp: u64,
    pub payload: Vec<i16>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StationInfo {
    pub name: String,
    pub session: u16,
    pub tx: bool,
    pub monitor: bool,
    /// Level in dBFS (0.0 = full scale, negative). `None` means silence.
    pub level_dbfs: Option<f32>,
    /// Signal-to-noise estimate in dB. `None` when unavailable.
    pub snr_db: Option<f32>,
    /// Buffered audio ahead of the mixer, in frames. `None` when unavailable.
    pub buffer_frames: Option<f32>,
    /// Current resampling correction in parts per million.
    pub rate_ppm: Option<f32>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ChannelInfo {
    pub name: String,
    pub stations: Vec<StationInfo>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Roster {
    pub channel: String,
    pub stations: Vec<StationInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StatusRequest {
    pub token: String,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct StatusResponse {
    pub channels: Vec<ChannelInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErrorMsg {
    pub code: u8,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    Join(Join),
    JoinAck(JoinAck),
    JoinNack(JoinNack),
    Audio(AudioFrame),
    Leave,
    Keepalive,
    StatusRequest(StatusRequest),
    StatusResponse(StatusResponse),
    Roster(Roster),
    Error(ErrorMsg),
}

impl Message {
    pub fn msg_type(&self) -> MsgType {
        match self {
            Message::Join(_) => MsgType::Join,
            Message::JoinAck(_) => MsgType::JoinAck,
            Message::JoinNack(_) => MsgType::JoinNack,
            Message::Audio(_) => MsgType::Audio,
            Message::Leave => MsgType::Leave,
            Message::Keepalive => MsgType::Keepalive,
            Message::StatusRequest(_) => MsgType::StatusRequest,
            Message::StatusResponse(_) => MsgType::StatusResponse,
            Message::Roster(_) => MsgType::Roster,
            Message::Error(_) => MsgType::ErrorMessage,
        }
    }

    pub fn encode(&self) -> Result<Vec<u8>, ProtoError> {
        let mut out = Vec::with_capacity(64);
        match self {
            Message::Join(join) => {
                let flags = if join.monitor { FLAG_MONITOR } else { 0 };
                Header::new(MsgType::Join, 0, flags).write(&mut out);
                put_str(&mut out, &join.channel, MAX_NAME)?;
                put_str(&mut out, &join.station, MAX_NAME)?;
                put_str(&mut out, &join.token, MAX_TOKEN)?;
                out.extend_from_slice(&join.sample_rate.to_le_bytes());
                out.push(join.channels);
                out.push(join.format);
            }
            Message::JoinAck(ack) => {
                Header::new(MsgType::JoinAck, ack.session, ack.flags).write(&mut out);
                put_str(&mut out, &ack.channel, MAX_NAME)?;
                out.extend_from_slice(&ack.sample_rate.to_le_bytes());
                out.extend_from_slice(&ack.frame_samples.to_le_bytes());
                out.push(ack.flags);
            }
            Message::JoinNack(nack) => {
                Header::new(MsgType::JoinNack, 0, 0).write(&mut out);
                out.push(nack.code);
                put_str(&mut out, &nack.message, MAX_MESSAGE)?;
            }
            Message::Audio(frame) => {
                if frame.payload.len() != FRAME_SAMPLES {
                    return Err(ProtoError::BadLength(
                        "payload de audio",
                        frame.payload.len(),
                    ));
                }
                Header::new(MsgType::Audio, frame.session, 0).write(&mut out);
                out.extend_from_slice(&frame.seq.to_le_bytes());
                out.extend_from_slice(&frame.timestamp.to_le_bytes());
                for sample in &frame.payload {
                    out.extend_from_slice(&sample.to_le_bytes());
                }
            }
            Message::Leave => Header::new(MsgType::Leave, 0, 0).write(&mut out),
            Message::Keepalive => Header::new(MsgType::Keepalive, 0, 0).write(&mut out),
            Message::StatusRequest(request) => {
                Header::new(MsgType::StatusRequest, 0, 0).write(&mut out);
                put_str(&mut out, &request.token, MAX_TOKEN)?;
            }
            Message::StatusResponse(response) => {
                Header::new(MsgType::StatusResponse, 0, 0).write(&mut out);
                out.extend_from_slice(&encode_status_body(&response.channels));
            }
            Message::Roster(roster) => {
                Header::new(MsgType::Roster, 0, 0).write(&mut out);
                out.extend_from_slice(&encode_roster_body(roster));
            }
            Message::Error(error) => {
                Header::new(MsgType::ErrorMessage, 0, 0).write(&mut out);
                out.push(error.code);
                put_str(&mut out, &error.message, MAX_MESSAGE)?;
            }
        }
        if out.len() > MAX_DATAGRAM {
            return Err(ProtoError::TooLarge(out.len()));
        }
        Ok(out)
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtoError> {
        let header = Header::parse(buf)?;
        let mut pos = HEADER_LEN;
        let message = match header.msg_type {
            MsgType::Join => {
                let channel = get_str(buf, &mut pos, MAX_NAME)?;
                let station = get_str(buf, &mut pos, MAX_NAME)?;
                let token = get_str(buf, &mut pos, MAX_TOKEN)?;
                let sample_rate = get_u32(buf, &mut pos)?;
                let channels = get_u8(buf, &mut pos)?;
                let format = get_u8(buf, &mut pos)?;
                Message::Join(Join {
                    channel,
                    station,
                    token,
                    sample_rate,
                    channels,
                    format,
                    monitor: header.flags & FLAG_MONITOR != 0,
                })
            }
            MsgType::JoinAck => {
                let channel = get_str(buf, &mut pos, MAX_NAME)?;
                let sample_rate = get_u32(buf, &mut pos)?;
                let frame_samples = get_u16(buf, &mut pos)?;
                let flags = get_u8(buf, &mut pos)?;
                Message::JoinAck(JoinAck {
                    session: header.session,
                    channel,
                    sample_rate,
                    frame_samples,
                    flags,
                })
            }
            MsgType::JoinNack => {
                let code = get_u8(buf, &mut pos)?;
                let message = get_str(buf, &mut pos, MAX_MESSAGE)?;
                Message::JoinNack(JoinNack { code, message })
            }
            MsgType::Audio => {
                if buf.len() != AUDIO_HEADER_LEN + FRAME_BYTES {
                    return Err(ProtoError::BadLength("audio", buf.len()));
                }
                let seq = get_u32(buf, &mut pos)?;
                let timestamp = get_u64(buf, &mut pos)?;
                let mut payload = Vec::with_capacity(FRAME_SAMPLES);
                for _ in 0..FRAME_SAMPLES {
                    payload.push(get_i16(buf, &mut pos)?);
                }
                Message::Audio(AudioFrame {
                    session: header.session,
                    seq,
                    timestamp,
                    payload,
                })
            }
            MsgType::Leave => Message::Leave,
            MsgType::Keepalive => Message::Keepalive,
            MsgType::StatusRequest => {
                let token = get_str(buf, &mut pos, MAX_TOKEN)?;
                Message::StatusRequest(StatusRequest { token })
            }
            MsgType::StatusResponse => {
                let channels = decode_status_body(buf, &mut pos)?;
                Message::StatusResponse(StatusResponse { channels })
            }
            MsgType::Roster => {
                let roster = decode_roster_body(buf, &mut pos)?;
                Message::Roster(roster)
            }
            MsgType::ErrorMessage => {
                let code = get_u8(buf, &mut pos)?;
                let message = get_str(buf, &mut pos, MAX_MESSAGE)?;
                Message::Error(ErrorMsg { code, message })
            }
        };
        if pos != buf.len() {
            return Err(ProtoError::BadLength(
                "mensaje con bytes sobrantes",
                buf.len() - pos,
            ));
        }
        Ok(message)
    }
}

fn put_str(out: &mut Vec<u8>, value: &str, max: usize) -> Result<(), ProtoError> {
    let bytes = value.as_bytes();
    if bytes.len() > max {
        return Err(if max == MAX_TOKEN {
            ProtoError::TokenTooLong
        } else {
            ProtoError::NameTooLong
        });
    }
    out.push(bytes.len() as u8);
    out.extend_from_slice(bytes);
    Ok(())
}

fn get_str(buf: &[u8], pos: &mut usize, max: usize) -> Result<String, ProtoError> {
    let len = get_u8(buf, pos)? as usize;
    if len > max {
        return Err(if max == MAX_TOKEN {
            ProtoError::TokenTooLong
        } else {
            ProtoError::NameTooLong
        });
    }
    let end = *pos + len;
    if end > buf.len() {
        return Err(ProtoError::TooShort(buf.len()));
    }
    let value = std::str::from_utf8(&buf[*pos..end]).map_err(|_| ProtoError::BadUtf8)?;
    *pos = end;
    Ok(value.to_string())
}

fn get_u8(buf: &[u8], pos: &mut usize) -> Result<u8, ProtoError> {
    if *pos + 1 > buf.len() {
        return Err(ProtoError::TooShort(buf.len()));
    }
    let value = buf[*pos];
    *pos += 1;
    Ok(value)
}

fn get_u16(buf: &[u8], pos: &mut usize) -> Result<u16, ProtoError> {
    if *pos + 2 > buf.len() {
        return Err(ProtoError::TooShort(buf.len()));
    }
    let value = u16::from_le_bytes([buf[*pos], buf[*pos + 1]]);
    *pos += 2;
    Ok(value)
}

fn get_u32(buf: &[u8], pos: &mut usize) -> Result<u32, ProtoError> {
    if *pos + 4 > buf.len() {
        return Err(ProtoError::TooShort(buf.len()));
    }
    let value = u32::from_le_bytes([buf[*pos], buf[*pos + 1], buf[*pos + 2], buf[*pos + 3]]);
    *pos += 4;
    Ok(value)
}

fn get_u64(buf: &[u8], pos: &mut usize) -> Result<u64, ProtoError> {
    if *pos + 8 > buf.len() {
        return Err(ProtoError::TooShort(buf.len()));
    }
    let mut bytes = [0u8; 8];
    bytes.copy_from_slice(&buf[*pos..*pos + 8]);
    *pos += 8;
    Ok(u64::from_le_bytes(bytes))
}

fn get_i16(buf: &[u8], pos: &mut usize) -> Result<i16, ProtoError> {
    if *pos + 2 > buf.len() {
        return Err(ProtoError::TooShort(buf.len()));
    }
    let value = i16::from_le_bytes([buf[*pos], buf[*pos + 1]]);
    *pos += 2;
    Ok(value)
}

fn encode_station(out: &mut Vec<u8>, station: &StationInfo) -> Result<(), ProtoError> {
    put_str(out, &station.name, MAX_NAME)?;
    out.extend_from_slice(&station.session.to_le_bytes());
    let mut flags = 0u8;
    if station.monitor {
        flags |= FLAG_MONITOR;
    }
    if station.tx {
        flags |= FLAG_TX;
    }
    out.push(flags);
    out.extend_from_slice(&dbfs_to_wire(station.level_dbfs).to_le_bytes());
    out.extend_from_slice(&snr_to_wire(station.snr_db).to_le_bytes());
    out.extend_from_slice(&scaled_to_wire(station.buffer_frames, 100.0).to_le_bytes());
    out.extend_from_slice(&scaled_to_wire(station.rate_ppm, 1.0).to_le_bytes());
    Ok(())
}

fn decode_station(buf: &[u8], pos: &mut usize) -> Result<StationInfo, ProtoError> {
    let name = get_str(buf, pos, MAX_NAME)?;
    let session = get_u16(buf, pos)?;
    let flags = get_u8(buf, pos)?;
    let level = wire_to_dbfs(get_i16(buf, pos)?);
    let snr = wire_to_snr(get_i16(buf, pos)?);
    let buffer_frames = wire_to_scaled(get_i16(buf, pos)?, 100.0);
    let rate_ppm = wire_to_scaled(get_i16(buf, pos)?, 1.0);
    Ok(StationInfo {
        name,
        session,
        tx: flags & FLAG_TX != 0,
        monitor: flags & FLAG_MONITOR != 0,
        level_dbfs: level,
        snr_db: snr,
        buffer_frames,
        rate_ppm,
    })
}

fn dbfs_to_wire(value: Option<f32>) -> i16 {
    match value {
        Some(db) if db.is_finite() => (db * 100.0).clamp(-32_000.0, 0.0) as i16,
        _ => i16::MIN,
    }
}

fn wire_to_dbfs(value: i16) -> Option<f32> {
    if value == i16::MIN {
        None
    } else {
        Some(value as f32 / 100.0)
    }
}

fn scaled_to_wire(value: Option<f32>, scale: f32) -> i16 {
    match value {
        Some(value) if value.is_finite() => (value * scale).clamp(-32_000.0, 32_000.0) as i16,
        _ => i16::MIN,
    }
}

fn wire_to_scaled(value: i16, scale: f32) -> Option<f32> {
    if value == i16::MIN {
        None
    } else {
        Some(value as f32 / scale)
    }
}

fn snr_to_wire(value: Option<f32>) -> i16 {
    match value {
        Some(db) if db.is_finite() => (db * 100.0).clamp(-32_000.0, 32_000.0) as i16,
        _ => i16::MIN,
    }
}

fn wire_to_snr(value: i16) -> Option<f32> {
    if value == i16::MIN {
        None
    } else {
        Some(value as f32 / 100.0)
    }
}

fn encode_status_body(channels: &[ChannelInfo]) -> Vec<u8> {
    let mut encoded: Vec<Vec<u8>> = Vec::new();
    for channel in channels {
        let mut body = Vec::new();
        if put_str(&mut body, &channel.name, MAX_NAME).is_err() {
            continue;
        }
        let count_pos = body.len();
        body.extend_from_slice(&0u16.to_le_bytes());
        let mut count = 0u16;
        for station in &channel.stations {
            let mut station_body = Vec::new();
            if encode_station(&mut station_body, station).is_err() {
                break;
            }
            if HEADER_LEN + 2 + body.len() + station_body.len() > MAX_DATAGRAM {
                break;
            }
            body.extend_from_slice(&station_body);
            count += 1;
        }
        body[count_pos..count_pos + 2].copy_from_slice(&count.to_le_bytes());
        encoded.push(body);
    }

    let mut out = Vec::new();
    out.extend_from_slice(&0u16.to_le_bytes());
    let mut count = 0u16;
    for body in encoded {
        if HEADER_LEN + out.len() + body.len() > MAX_DATAGRAM {
            break;
        }
        out.extend_from_slice(&body);
        count += 1;
    }
    out[0..2].copy_from_slice(&count.to_le_bytes());
    out
}

fn decode_status_body(buf: &[u8], pos: &mut usize) -> Result<Vec<ChannelInfo>, ProtoError> {
    let channel_count = get_u16(buf, pos)? as usize;
    if channel_count > 256 {
        return Err(ProtoError::Invalid("demasiados canales"));
    }
    let mut channels = Vec::with_capacity(channel_count);
    for _ in 0..channel_count {
        let name = get_str(buf, pos, MAX_NAME)?;
        let station_count = get_u16(buf, pos)? as usize;
        if station_count > 256 {
            return Err(ProtoError::Invalid("demasiadas estaciones"));
        }
        let mut stations = Vec::with_capacity(station_count);
        for _ in 0..station_count {
            stations.push(decode_station(buf, pos)?);
        }
        channels.push(ChannelInfo { name, stations });
    }
    Ok(channels)
}

fn encode_roster_body(roster: &Roster) -> Vec<u8> {
    let mut body = Vec::new();
    if put_str(&mut body, &roster.channel, MAX_NAME).is_err() {
        return body;
    }
    let count_pos = body.len();
    body.extend_from_slice(&0u16.to_le_bytes());
    let mut count = 0u16;
    for station in &roster.stations {
        let mut station_body = Vec::new();
        if encode_station(&mut station_body, station).is_err() {
            break;
        }
        if HEADER_LEN + body.len() + station_body.len() > MAX_DATAGRAM {
            break;
        }
        body.extend_from_slice(&station_body);
        count += 1;
    }
    body[count_pos..count_pos + 2].copy_from_slice(&count.to_le_bytes());
    body
}

fn decode_roster_body(buf: &[u8], pos: &mut usize) -> Result<Roster, ProtoError> {
    let channel = get_str(buf, pos, MAX_NAME)?;
    let count = get_u16(buf, pos)? as usize;
    if count > 256 {
        return Err(ProtoError::Invalid("demasiadas estaciones"));
    }
    let mut stations = Vec::with_capacity(count);
    for _ in 0..count {
        stations.push(decode_station(buf, pos)?);
    }
    Ok(Roster { channel, stations })
}

/// Tracks sequence numbers so duplicate or very old audio frames can be
/// discarded without losing frames that arrive slightly out of order.
#[derive(Debug, Default)]
pub struct SequenceTracker {
    max: Option<u32>,
    recent: VecDeque<u32>,
}

impl SequenceTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns `true` when the sequence number should be processed.
    pub fn accept(&mut self, seq: u32) -> bool {
        const REORDER_WINDOW: u32 = 128;
        match self.max {
            None => {
                self.max = Some(seq);
                self.remember(seq);
                true
            }
            Some(max) => {
                if seq == max {
                    return false;
                }
                if seq.wrapping_sub(max) < (1 << 31) {
                    self.max = Some(seq);
                    self.remember(seq);
                    true
                } else if max.wrapping_sub(seq) > REORDER_WINDOW || self.recent.contains(&seq) {
                    false
                } else {
                    self.remember(seq);
                    true
                }
            }
        }
    }

    fn remember(&mut self, seq: u32) {
        self.recent.push_back(seq);
        if self.recent.len() > 256 {
            self.recent.pop_front();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_audio() -> Message {
        let payload = (0..FRAME_SAMPLES)
            .map(|i| (i as i16).wrapping_mul(7))
            .collect();
        Message::Audio(AudioFrame {
            session: 42,
            seq: 9,
            timestamp: 123_456,
            payload,
        })
    }

    fn sample_status() -> Message {
        Message::StatusResponse(StatusResponse {
            channels: vec![
                ChannelInfo {
                    name: "20m".into(),
                    stations: vec![
                        StationInfo {
                            name: "estacion1".into(),
                            session: 1,
                            tx: true,
                            monitor: false,
                            level_dbfs: Some(-18.25),
                            snr_db: Some(21.5),
                            buffer_frames: Some(3.0),
                            rate_ppm: Some(12.0),
                        },
                        StationInfo {
                            name: "estacion2".into(),
                            session: 2,
                            tx: false,
                            monitor: true,
                            level_dbfs: None,
                            snr_db: None,
                            buffer_frames: None,
                            rate_ppm: None,
                        },
                    ],
                },
                ChannelInfo {
                    name: "40m".into(),
                    stations: vec![],
                },
            ],
        })
    }

    #[test]
    fn join_roundtrip() {
        let message = Message::Join(Join {
            channel: "20m".into(),
            station: "estacion1".into(),
            token: "secreto".into(),
            sample_rate: SAMPLE_RATE,
            channels: 1,
            format: 0,
            monitor: false,
        });
        let decoded = Message::decode(&message.encode().unwrap()).unwrap();
        assert_eq!(message, decoded);
    }

    #[test]
    fn audio_roundtrip_and_mtu() {
        let message = sample_audio();
        let encoded = message.encode().unwrap();
        assert!(encoded.len() <= MAX_DATAGRAM);
        assert_eq!(Message::decode(&encoded).unwrap(), message);
    }

    #[test]
    fn status_roundtrip() {
        let message = sample_status();
        let decoded = Message::decode(&message.encode().unwrap()).unwrap();
        assert_eq!(message, decoded);
    }

    #[test]
    fn roster_roundtrip() {
        let message = Message::Roster(Roster {
            channel: "40m".into(),
            stations: vec![StationInfo {
                name: "estacion3".into(),
                session: 7,
                tx: false,
                monitor: false,
                level_dbfs: Some(-91.0),
                snr_db: None,
                buffer_frames: Some(2.5),
                rate_ppm: Some(-8.0),
            }],
        });
        let decoded = Message::decode(&message.encode().unwrap()).unwrap();
        assert_eq!(message, decoded);
    }

    #[test]
    fn rejects_bad_magic() {
        let mut bytes = Message::Keepalive.encode().unwrap();
        bytes[0] = 0;
        bytes[1] = 0;
        assert_eq!(Message::decode(&bytes), Err(ProtoError::BadMagic(0)));
    }

    #[test]
    fn rejects_bad_version() {
        let mut bytes = Message::Keepalive.encode().unwrap();
        bytes[2] = VERSION + 1;
        assert_eq!(
            Message::decode(&bytes),
            Err(ProtoError::BadVersion(VERSION + 1))
        );
    }

    #[test]
    fn rejects_unknown_type() {
        let mut bytes = Message::Keepalive.encode().unwrap();
        bytes[3] = 200;
        assert_eq!(Message::decode(&bytes), Err(ProtoError::UnknownType(200)));
    }

    #[test]
    fn rejects_short_datagram() {
        assert_eq!(Message::decode(&[0u8; 4]), Err(ProtoError::TooShort(4)));
    }

    #[test]
    fn rejects_wrong_audio_length() {
        let mut bytes = Message::Keepalive.encode().unwrap();
        bytes[3] = MsgType::Audio as u8;
        assert!(matches!(
            Message::decode(&bytes),
            Err(ProtoError::BadLength("audio", _))
        ));
    }

    #[test]
    fn rejects_oversized_name() {
        let message = Message::Join(Join {
            channel: "x".repeat(MAX_NAME + 1),
            station: "a".into(),
            token: "t".into(),
            sample_rate: SAMPLE_RATE,
            channels: 1,
            format: 0,
            monitor: false,
        });
        assert_eq!(message.encode(), Err(ProtoError::NameTooLong));
    }

    #[test]
    fn status_truncates_to_mtu() {
        let stations: Vec<StationInfo> = (0..64)
            .map(|i| StationInfo {
                name: format!("estacion-{i:02}"),
                session: i as u16,
                tx: i % 2 == 0,
                monitor: false,
                level_dbfs: Some(-20.0),
                snr_db: Some(10.0),
                buffer_frames: Some(3.0),
                rate_ppm: Some(0.0),
            })
            .collect();
        let message = Message::StatusResponse(StatusResponse {
            channels: (0..8)
                .map(|i| ChannelInfo {
                    name: format!("canal-{i}"),
                    stations: stations.clone(),
                })
                .collect(),
        });
        let encoded = message.encode().unwrap();
        assert!(encoded.len() <= MAX_DATAGRAM);
        let decoded = Message::decode(&encoded).unwrap();
        assert!(matches!(decoded, Message::StatusResponse(_)));
    }

    #[test]
    fn sequence_tracker_accepts_in_order() {
        let mut tracker = SequenceTracker::new();
        assert!(tracker.accept(10));
        assert!(tracker.accept(11));
        assert!(tracker.accept(12));
    }

    #[test]
    fn sequence_tracker_rejects_duplicates() {
        let mut tracker = SequenceTracker::new();
        assert!(tracker.accept(10));
        assert!(!tracker.accept(10));
    }

    #[test]
    fn sequence_tracker_accepts_reordered_within_window() {
        let mut tracker = SequenceTracker::new();
        assert!(tracker.accept(10));
        assert!(tracker.accept(12));
        assert!(tracker.accept(11));
    }

    #[test]
    fn sequence_tracker_rejects_stale() {
        let mut tracker = SequenceTracker::new();
        assert!(tracker.accept(10));
        assert!(tracker.accept(1000));
        assert!(!tracker.accept(11));
    }
}
