//! A Codex Voice call whose WebRTC side runs here, for browsers that cannot reach the
//! provider's media servers. Media uses ICE-TCP, so it can pass an ordinary proxy; the
//! browser exchanges PCM16 audio and `oai-events` JSON with this process over a WebSocket.
use crate::proxy_tunnel::Route;
use anyhow::{Context, Result, anyhow};
use std::collections::{HashMap, VecDeque};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};
use str0m::change::{SdpAnswer, SdpPendingOffer};
use str0m::channel::ChannelId;
use str0m::media::{Direction, Frequency, MediaKind, MediaTime, Mid};
use str0m::net::{Protocol, Receive, TcpType};
use str0m::{Candidate, Event, IceConnectionState, Input, Output, Rtc};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, watch};
use tokio::task::{AbortHandle, JoinSet};

const SAMPLE_RATE: u32 = 24_000;
/// 20 ms of 24 kHz mono audio.
const FRAME_SAMPLES: usize = 480;
pub(crate) const FRAME_BYTES: usize = FRAME_SAMPLES * 2;
/// RTP counts Opus at 48 kHz whatever rate was encoded.
const FRAME_RTP: u64 = 960;
const MAX_RTP_LAG: u64 = 4_800;
const MAX_OPUS_SAMPLES: usize = SAMPLE_RATE as usize * 120 / 1000;
const MAX_OPUS_BYTES: usize = 1_275;
/// Live audio is dropped rather than delayed when a side falls behind.
const QUEUED_AUDIO: usize = 25;
const QUEUED_COMMANDS: usize = 64;
const QUEUED_EVENTS: usize = 1_024;
const MAX_SERVERS: usize = 4;
const OPEN_TIMEOUT: Duration = Duration::from_secs(8);
const READY_TIMEOUT: Duration = Duration::from_secs(15);
/// A connected call that no browser takes must not keep running at the provider.
const ATTACH_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BridgeError {
    Proxy,
    Connect,
    Timeout,
    Closed,
}

impl BridgeError {
    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::Proxy => "bridge_proxy_failed",
            Self::Connect => "bridge_connect_failed",
            Self::Timeout => "bridge_timeout",
            Self::Closed => "bridge_closed",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Phase {
    Connecting,
    Ready,
    Failed(BridgeError),
}

/// The browser's side of the bridge. Only one browser connection can hold it.
pub(crate) struct Media {
    pub phase: watch::Receiver<Phase>,
    pub events: mpsc::Receiver<String>,
    pub audio: mpsc::Receiver<Vec<u8>>,
    pub commands: mpsc::Sender<String>,
    pub microphone: mpsc::Sender<Vec<u8>>,
}

pub(crate) struct Bridge {
    media: StdMutex<Option<Media>>,
    attached: Arc<AtomicBool>,
    task: AbortHandle,
}

impl Bridge {
    pub(crate) fn attach(&self) -> Option<Media> {
        let media = self
            .media
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take()?;
        self.attached.store(true, Ordering::Release);
        Some(media)
    }

    pub(crate) fn close(&self) {
        self.task.abort();
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        self.close();
    }
}

/// A local offer waiting for the provider's answer.
pub(super) struct Offer {
    rtc: Rtc,
    pending: SdpPendingOffer,
    mid: Mid,
    channel: ChannelId,
    sdp: String,
}

impl Offer {
    pub(super) fn new() -> Result<Self> {
        let mut rtc = Rtc::builder()
            .clear_codecs()
            .enable_opus(true)
            .build(Instant::now());
        let mut changes = rtc.sdp_api();
        let mid = changes.add_media(MediaKind::Audio, Direction::SendRecv, None, None, None);
        let channel = changes.add_channel("oai-events".into());
        let (offer, pending) = changes.apply().context("create Codex Voice offer")?;
        Ok(Self {
            rtc,
            pending,
            mid,
            channel,
            sdp: offer.to_sdp_string(),
        })
    }

    pub(super) fn sdp(&self) -> &str {
        &self.sdp
    }

    /// `local` allows servers on this computer, which only a local provider can name.
    pub(super) fn connect(
        mut self,
        answer: &str,
        local: bool,
        route: impl Fn(SocketAddr) -> Route,
    ) -> Result<Arc<Bridge>> {
        let servers = tcp_servers(answer, local);
        if servers.is_empty() {
            return Err(anyhow!("Codex Voice offered no TCP media server"));
        }
        let answer = SdpAnswer::from_sdp_string(answer)
            .map_err(|_| anyhow!("Codex Voice answer SDP is invalid"))?;
        self.rtc
            .sdp_api()
            .accept_answer(self.pending, answer)
            .context("accept Codex Voice answer")?;
        let mut dials = JoinSet::new();
        for server in servers {
            dials.spawn(open(route(server), server));
        }
        let (phase, phase_seen) = watch::channel(Phase::Connecting);
        let (events, events_seen) = mpsc::channel(QUEUED_EVENTS);
        let (audio, audio_seen) = mpsc::channel(QUEUED_AUDIO);
        let (commands, commands_sent) = mpsc::channel(QUEUED_COMMANDS);
        let (microphone, microphone_sent) = mpsc::channel(QUEUED_AUDIO);
        let attached = Arc::new(AtomicBool::new(false));
        let peer = Peer {
            rtc: self.rtc,
            mid: self.mid,
            channel: self.channel,
            encoder: opus::Encoder::new(SAMPLE_RATE, opus::Channels::Mono, opus::Application::Voip)
                .context("create Opus encoder")?,
            decoder: opus::Decoder::new(SAMPLE_RATE, opus::Channels::Mono)
                .context("create Opus decoder")?,
            links: HashMap::new(),
            waiting: VecDeque::new(),
            decoded: Vec::new(),
            started: None,
            next_rtp: 0,
            attached: Arc::clone(&attached),
            events,
            audio,
        };
        let task = tokio::spawn(async move {
            let error = peer
                .run(dials, commands_sent, microphone_sent, &phase)
                .await;
            // One safe line; never the address of a proxy or anything that was said.
            cccc_runtime::diagnostic(format_args!("[cccc] Codex Voice bridge: {}", error.code()));
            phase.send_replace(Phase::Failed(error));
        })
        .abort_handle();
        Ok(Arc::new(Bridge {
            media: StdMutex::new(Some(Media {
                phase: phase_seen,
                events: events_seen,
                audio: audio_seen,
                commands,
                microphone,
            })),
            attached,
            task,
        }))
    }
}

/// The answer's ICE-TCP servers, IPv4 first because proxies more often support it.
fn tcp_servers(answer: &str, local: bool) -> Vec<SocketAddr> {
    let mut servers: Vec<SocketAddr> = answer
        .lines()
        .filter_map(|line| line.trim().strip_prefix("a=candidate:"))
        .filter_map(|candidate| {
            // foundation component transport priority address port "typ" kind ["tcptype" role]
            let fields: Vec<&str> = candidate.split_ascii_whitespace().collect();
            let [_, "1", transport, _, address, port, ..] = fields[..] else {
                return None;
            };
            let waits_for_us = fields.windows(2).any(|pair| pair == ["tcptype", "passive"]);
            if !transport.eq_ignore_ascii_case("tcp") || !waits_for_us {
                return None;
            }
            let address = address.parse::<IpAddr>().ok()?.to_canonical();
            let port = port.parse().ok().filter(|port| *port != 0)?;
            (local || routable(address)).then(|| SocketAddr::new(address, port))
        })
        .collect();
    servers.sort_by_key(SocketAddr::is_ipv6);
    servers.dedup();
    servers.truncate(MAX_SERVERS);
    servers
}

/// Not this computer, its own network segment or a group address: the answer comes from the
/// network and must not direct connections there.
fn routable(address: IpAddr) -> bool {
    !address.is_loopback()
        && !address.is_unspecified()
        && !address.is_multicast()
        && match address {
            IpAddr::V4(address) => !address.is_link_local() && !address.is_broadcast(),
            IpAddr::V6(address) => !address.is_unicast_link_local(),
        }
}

struct Link {
    server: SocketAddr,
    local: SocketAddr,
    stream: TcpStream,
}

async fn open(route: Route, server: SocketAddr) -> std::result::Result<Link, BridgeError> {
    let host = server.ip().to_string();
    let (failure, stream) = match route {
        Route::Unavailable => return Err(BridgeError::Proxy),
        Route::Direct => (
            BridgeError::Connect,
            tokio::time::timeout(OPEN_TIMEOUT, TcpStream::connect(server))
                .await
                .ok()
                .and_then(|result| result.ok()),
        ),
        Route::Proxy(proxy) => (
            BridgeError::Proxy,
            tokio::time::timeout(OPEN_TIMEOUT, proxy.open_tunnel(&host, server.port()))
                .await
                .ok()
                .and_then(|result| result.ok()),
        ),
    };
    let stream = stream.ok_or(failure)?;
    stream.set_nodelay(true).map_err(|_| failure)?;
    let mut local = stream.local_addr().map_err(|_| failure)?;
    // ICE pairs addresses of one family, while a proxy may be reached over the other.
    if local.is_ipv4() != server.is_ipv4() {
        local.set_ip(match server {
            SocketAddr::V4(_) => Ipv4Addr::LOCALHOST.into(),
            SocketAddr::V6(_) => Ipv6Addr::LOCALHOST.into(),
        });
    }
    Ok(Link {
        server,
        local,
        stream,
    })
}

/// Local and remote address of one TCP connection.
type LinkKey = (SocketAddr, SocketAddr);
/// `None` reports that the connection ended.
type Packet = (LinkKey, Option<Vec<u8>>);

struct Peer {
    rtc: Rtc,
    mid: Mid,
    channel: ChannelId,
    encoder: opus::Encoder,
    decoder: opus::Decoder,
    links: HashMap<LinkKey, mpsc::Sender<Vec<u8>>>,
    /// Commands the data channel has not accepted yet, in order.
    waiting: VecDeque<String>,
    decoded: Vec<i16>,
    /// Set when `oai-events` opens.
    started: Option<Instant>,
    next_rtp: u64,
    attached: Arc<AtomicBool>,
    events: mpsc::Sender<String>,
    audio: mpsc::Sender<Vec<u8>>,
}

impl Peer {
    async fn run(
        mut self,
        mut dials: JoinSet<std::result::Result<Link, BridgeError>>,
        mut commands: mpsc::Receiver<String>,
        mut microphone: mpsc::Receiver<Vec<u8>>,
        phase: &watch::Sender<Phase>,
    ) -> BridgeError {
        let deadline = tokio::time::sleep(READY_TIMEOUT);
        tokio::pin!(deadline);
        let unattended = tokio::time::sleep(ATTACH_TIMEOUT);
        tokio::pin!(unattended);
        let abandoned = self.events.clone();
        let (packets, mut received) = mpsc::channel::<Packet>(256);
        // Dropped with this call, which closes every connection.
        let mut io = JoinSet::new();
        loop {
            let ready = self.started.is_some();
            let wake = match self.drain() {
                Ok(wake) => wake,
                Err(error) => return error,
            };
            if !ready && self.started.is_some() {
                phase.send_replace(Phase::Ready);
            }
            let ready = self.started.is_some();
            tokio::select! {
                () = &mut deadline, if !ready => return BridgeError::Timeout,
                () = &mut unattended, if !unattended.is_elapsed() => {
                    if !self.attached.load(Ordering::Acquire) {
                        return BridgeError::Timeout;
                    }
                }
                // The browser's side is gone, even if its connection never started.
                () = abandoned.closed() => return BridgeError::Closed,
                Some(dialed) = dials.join_next(), if !dials.is_empty() => {
                    match dialed.unwrap_or(Err(BridgeError::Connect)) {
                        Ok(link) => self.add(link, &packets, &mut io),
                        Err(error) if dials.is_empty() && self.links.is_empty() => return error,
                        Err(_) => {}
                    }
                }
                Some((key, packet)) = received.recv() => match packet {
                    Some(packet) => {
                        // STUN, DTLS, RTP and RTCP share the connection; ignore anything else.
                        if let Ok(packet) = Receive::new(Protocol::Tcp, key.1, key.0, &packet)
                            && self.rtc.handle_input(Input::Receive(Instant::now(), packet)).is_err()
                        {
                            return self.failure();
                        }
                    }
                    None => {
                        self.links.remove(&key);
                        if self.links.is_empty() && dials.is_empty() {
                            return self.failure();
                        }
                    }
                },
                Some(command) = commands.recv(), if self.waiting.is_empty() => {
                    self.waiting.push_back(command);
                }
                Some(frame) = microphone.recv() => {
                    if ready && self.speak(&frame).is_err() {
                        return BridgeError::Closed;
                    }
                }
                () = tokio::time::sleep_until(wake.into()) => {}
            }
            while io.try_join_next().is_some() {}
            if self
                .rtc
                .handle_input(Input::Timeout(Instant::now()))
                .is_err()
            {
                return self.failure();
            }
        }
    }

    fn failure(&self) -> BridgeError {
        if self.started.is_some() {
            BridgeError::Closed
        } else {
            BridgeError::Connect
        }
    }

    fn add(&mut self, link: Link, packets: &mpsc::Sender<Packet>, io: &mut JoinSet<()>) {
        let key = (link.local, link.server);
        let Ok(candidate) = Candidate::builder()
            .tcp()
            .host(link.local)
            .tcptype(TcpType::Active)
            .build()
        else {
            return;
        };
        let (mut reader, mut writer) = link.stream.into_split();
        let (outgoing, mut queue) = mpsc::channel::<Vec<u8>>(256);
        self.links.insert(key, outgoing);
        self.rtc.add_local_candidate(candidate);
        let packets = packets.clone();
        // RFC 4571: each packet follows its length as two bytes.
        io.spawn(async move {
            while let Ok(length) = reader.read_u16().await {
                let mut packet = vec![0; usize::from(length)];
                if reader.read_exact(&mut packet).await.is_err()
                    || packets.send((key, Some(packet))).await.is_err()
                {
                    break;
                }
            }
            let _ = packets.send((key, None)).await;
        });
        io.spawn(async move {
            while let Some(packet) = queue.recv().await {
                if writer.write_all(&packet).await.is_err() {
                    break;
                }
            }
        });
    }

    /// Send and report everything the WebRTC state has produced, and return when it next
    /// needs time.
    fn drain(&mut self) -> std::result::Result<Instant, BridgeError> {
        loop {
            if self.started.is_some()
                && let Some(command) = self.waiting.front()
                && let Some(mut channel) = self.rtc.channel(self.channel)
            {
                match channel.write(false, command.as_bytes()) {
                    Ok(true) => {
                        self.waiting.pop_front();
                    }
                    // The provider has not taken earlier commands yet.
                    Ok(false) => {}
                    Err(_) => return Err(BridgeError::Closed),
                }
            }
            if !self.rtc.is_alive() {
                return Err(self.failure());
            }
            match self.rtc.poll_output().map_err(|_| self.failure())? {
                Output::Timeout(wake) => return Ok(wake),
                Output::Transmit(packet) => {
                    let Some(link) = self.links.get(&(packet.source, packet.destination)) else {
                        continue;
                    };
                    let contents: &[u8] = &packet.contents;
                    let Ok(length) = u16::try_from(contents.len()) else {
                        continue;
                    };
                    let mut framed = Vec::with_capacity(contents.len() + 2);
                    framed.extend_from_slice(&length.to_be_bytes());
                    framed.extend_from_slice(contents);
                    // A full queue drops the packet, as a congested network would.
                    let _ = link.try_send(framed);
                }
                Output::Event(event) => self.event(event)?,
            }
        }
    }

    fn event(&mut self, event: Event) -> std::result::Result<(), BridgeError> {
        match event {
            Event::ChannelOpen(id, _) if id == self.channel => {
                self.started.get_or_insert_with(Instant::now);
            }
            Event::ChannelClose(id) if id == self.channel => return Err(BridgeError::Closed),
            Event::IceConnectionStateChange(IceConnectionState::Disconnected)
                if self.started.is_some() =>
            {
                return Err(BridgeError::Closed);
            }
            Event::ChannelData(data) if data.id == self.channel => {
                if let Ok(text) = String::from_utf8(data.data) {
                    // Losing an event would corrupt the conversation, so a browser that
                    // stopped reading ends the call instead.
                    self.events
                        .try_send(text)
                        .map_err(|_| BridgeError::Closed)?;
                }
            }
            Event::MediaData(media) if media.mid == self.mid => self.hear(&media.data),
            _ => {}
        }
        Ok(())
    }

    /// Browser audio to the provider.
    fn speak(&mut self, frame: &[u8]) -> Result<()> {
        let mut samples = [0_i16; FRAME_SAMPLES];
        for (sample, bytes) in samples.iter_mut().zip(frame.chunks_exact(2)) {
            *sample = i16::from_le_bytes([bytes[0], bytes[1]]);
        }
        let mut packet = [0; MAX_OPUS_BYTES];
        let length = self.encoder.encode(&samples, &mut packet)?;
        // Keep the clock moving across a gap, such as a suspended page.
        let elapsed = self.started.map_or(0, |started| {
            u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX) * 48
        });
        if elapsed > self.next_rtp + MAX_RTP_LAG {
            self.next_rtp = elapsed;
        }
        let writer = self.rtc.writer(self.mid).context("audio is not writable")?;
        let payload = writer
            .payload_params()
            .next()
            .context("Opus was not negotiated")?
            .pt();
        writer.write(
            payload,
            Instant::now(),
            MediaTime::new(self.next_rtp, Frequency::FORTY_EIGHT_KHZ),
            &packet[..length],
        )?;
        self.next_rtp += FRAME_RTP;
        Ok(())
    }

    /// Provider audio to the browser.
    fn hear(&mut self, packet: &[u8]) {
        if !self.attached.load(Ordering::Acquire) {
            return;
        }
        let mut samples = [0; MAX_OPUS_SAMPLES];
        let Ok(count) = self.decoder.decode(packet, &mut samples, false) else {
            return;
        };
        self.decoded.extend_from_slice(&samples[..count]);
        while self.decoded.len() >= FRAME_SAMPLES {
            let frame = self
                .decoded
                .drain(..FRAME_SAMPLES)
                .flat_map(i16::to_le_bytes)
                .collect();
            let _ = self.audio.try_send(frame);
        }
    }
}

#[cfg(test)]
#[path = "bridge_tests.rs"]
mod tests;
