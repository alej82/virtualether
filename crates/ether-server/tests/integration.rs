use std::net::SocketAddr;
use std::time::Duration;

use ether_proto::{AudioFrame, Join, Message, StatusRequest, FRAME_SAMPLES, SAMPLE_RATE};
use ether_server::{spawn, ChannelConfig, ServerConfig};
use tokio::net::UdpSocket;
use tokio::time::{timeout, Instant};

fn config(channels: &[&str]) -> ServerConfig {
    let mut config = ServerConfig {
        bind: "127.0.0.1:0".into(),
        token: "secreto".into(),
        ..Default::default()
    };
    for name in channels {
        config
            .channels
            .insert((*name).to_string(), ChannelConfig::default());
    }
    config
}

async fn join(
    socket: &UdpSocket,
    server: SocketAddr,
    channel: &str,
    station: &str,
    token: &str,
    monitor: bool,
) -> u16 {
    let message = Message::Join(Join {
        channel: channel.into(),
        station: station.into(),
        token: token.into(),
        sample_rate: SAMPLE_RATE,
        channels: 1,
        format: 0,
        monitor,
    });
    socket
        .send_to(&message.encode().unwrap(), server)
        .await
        .unwrap();
    loop {
        let mut buffer = [0u8; 2048];
        let (len, _) = timeout(Duration::from_secs(2), socket.recv_from(&mut buffer))
            .await
            .expect("timeout esperando JoinAck")
            .unwrap();
        match Message::decode(&buffer[..len]).unwrap() {
            Message::JoinAck(ack) => return ack.session,
            Message::JoinNack(nack) => panic!("join rechazado: {} {}", nack.code, nack.message),
            _ => continue,
        }
    }
}

async fn send_tone(
    socket: &UdpSocket,
    server: SocketAddr,
    session: u16,
    frames: usize,
    value: i16,
) {
    let payload = vec![value; FRAME_SAMPLES];
    for seq in 0..frames {
        let message = Message::Audio(AudioFrame {
            session,
            seq: seq as u32,
            timestamp: (seq * FRAME_SAMPLES) as u64,
            payload: payload.clone(),
        });
        socket
            .send_to(&message.encode().unwrap(), server)
            .await
            .unwrap();
    }
}

async fn wait_for_audio(
    socket: &UdpSocket,
    session: u16,
    minimum: i16,
    duration: Duration,
) -> bool {
    let deadline = Instant::now() + duration;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return false;
        }
        let mut buffer = [0u8; 2048];
        match timeout(remaining, socket.recv_from(&mut buffer)).await {
            Ok(Ok((len, _))) => {
                if let Ok(Message::Audio(frame)) = Message::decode(&buffer[..len]) {
                    if frame.session == session
                        && frame.payload.iter().any(|sample| sample.abs() >= minimum)
                    {
                        return true;
                    }
                }
            }
            _ => return false,
        }
    }
}

async fn assert_silence(socket: &UdpSocket, session: u16, duration: Duration) {
    let deadline = Instant::now() + duration;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return;
        }
        let mut buffer = [0u8; 2048];
        match timeout(remaining, socket.recv_from(&mut buffer)).await {
            Ok(Ok((len, _))) => {
                if let Ok(Message::Audio(frame)) = Message::decode(&buffer[..len]) {
                    if frame.session == session {
                        assert!(
                            frame.payload.iter().all(|sample| *sample == 0),
                            "se esperaba silencio y llegó audio"
                        );
                    }
                }
            }
            _ => return,
        }
    }
}

#[tokio::test]
async fn two_clients_one_transmits_and_mix_minus_holds() {
    let handle = spawn(config(&["20m"])).await.unwrap();
    let server = handle.addr;
    let a = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let b = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let a_session = join(&a, server, "20m", "estacion-a", "secreto", false).await;
    let b_session = join(&b, server, "20m", "estacion-b", "secreto", false).await;

    send_tone(&a, server, a_session, 40, 8000).await;

    assert!(
        wait_for_audio(&b, b_session, 1000, Duration::from_secs(2)).await,
        "b no recibió el audio de a"
    );
    assert_silence(&a, a_session, Duration::from_millis(250)).await;

    handle.shutdown().await;
}

#[tokio::test]
async fn channels_are_isolated() {
    let handle = spawn(config(&["20m", "40m"])).await.unwrap();
    let server = handle.addr;
    let a = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let c = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let a_session = join(&a, server, "20m", "estacion-a", "secreto", false).await;
    let c_session = join(&c, server, "40m", "estacion-c", "secreto", false).await;

    send_tone(&a, server, a_session, 40, 8000).await;

    assert_silence(&c, c_session, Duration::from_millis(300)).await;
    handle.shutdown().await;
}

#[tokio::test]
async fn invalid_token_is_rejected() {
    let handle = spawn(config(&["20m"])).await.unwrap();
    let server = handle.addr;
    let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let message = Message::Join(Join {
        channel: "20m".into(),
        station: "intruso".into(),
        token: "incorrecto".into(),
        sample_rate: SAMPLE_RATE,
        channels: 1,
        format: 0,
        monitor: false,
    });
    socket
        .send_to(&message.encode().unwrap(), server)
        .await
        .unwrap();
    let mut buffer = [0u8; 2048];
    let (len, _) = timeout(Duration::from_secs(2), socket.recv_from(&mut buffer))
        .await
        .expect("timeout")
        .unwrap();
    match Message::decode(&buffer[..len]).unwrap() {
        Message::JoinNack(nack) => assert_eq!(nack.code, 1),
        other => panic!("se esperaba JoinNack, llegó {:?}", other.msg_type()),
    }
    handle.shutdown().await;
}

#[tokio::test]
async fn status_lists_channels_and_stations() {
    let handle = spawn(config(&["20m", "40m"])).await.unwrap();
    let server = handle.addr;
    let a = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let b = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let c = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    join(&a, server, "20m", "a", "secreto", false).await;
    join(&b, server, "20m", "b", "secreto", false).await;
    join(&c, server, "40m", "c", "secreto", false).await;

    let query = Message::StatusRequest(StatusRequest {
        token: "secreto".into(),
    });
    a.send_to(&query.encode().unwrap(), server).await.unwrap();

    loop {
        let mut buffer = [0u8; 2048];
        let (len, _) = timeout(Duration::from_secs(2), a.recv_from(&mut buffer))
            .await
            .expect("timeout esperando status")
            .unwrap();
        if let Message::StatusResponse(response) = Message::decode(&buffer[..len]).unwrap() {
            assert_eq!(response.channels.len(), 2);
            let twenty = response.channels.iter().find(|c| c.name == "20m").unwrap();
            assert_eq!(twenty.stations.len(), 2);
            let forty = response.channels.iter().find(|c| c.name == "40m").unwrap();
            assert_eq!(forty.stations.len(), 1);
            break;
        }
    }

    handle.shutdown().await;
}

#[tokio::test]
async fn inactive_station_expires() {
    let mut config = config(&["20m"]);
    config.keepalive_ms = 100;
    config.timeout_ms = 300;
    let handle = spawn(config).await.unwrap();
    let server = handle.addr;
    let a = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    join(&a, server, "20m", "a", "secreto", false).await;

    tokio::time::sleep(Duration::from_millis(1500)).await;

    let query = Message::StatusRequest(StatusRequest {
        token: "secreto".into(),
    });
    a.send_to(&query.encode().unwrap(), server).await.unwrap();
    loop {
        let mut buffer = [0u8; 2048];
        let (len, _) = timeout(Duration::from_secs(2), a.recv_from(&mut buffer))
            .await
            .expect("timeout")
            .unwrap();
        if let Message::StatusResponse(response) = Message::decode(&buffer[..len]).unwrap() {
            assert_eq!(response.channels[0].stations.len(), 0);
            break;
        }
    }

    handle.shutdown().await;
}
