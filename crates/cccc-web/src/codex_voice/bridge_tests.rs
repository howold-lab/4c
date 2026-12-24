use super::*;
use tokio::net::TcpListener;

/// A stand-in provider: one passive ICE-TCP server that repeats events and audio.
async fn provider(offer: &str) -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("listener");
    let address = listener.local_addr().expect("address");
    let mut rtc = Rtc::builder()
        .clear_codecs()
        .enable_opus(true)
        .build(Instant::now());
    rtc.add_local_candidate(
        Candidate::builder()
            .tcp()
            .host(address)
            .tcptype(TcpType::Passive)
            .build()
            .expect("candidate"),
    );
    let answer = rtc
        .sdp_api()
        .accept_offer(str0m::change::SdpOffer::from_sdp_string(offer).expect("offer"))
        .expect("answer")
        .to_sdp_string();
    let task = tokio::spawn(async move {
        let (stream, client) = listener.accept().await.expect("accept");
        let (mut reader, mut writer) = stream.into_split();
        let (packets, mut received) = mpsc::channel(64);
        let reading = tokio::spawn(async move {
            while let Ok(length) = reader.read_u16().await {
                let mut packet = vec![0; usize::from(length)];
                if reader.read_exact(&mut packet).await.is_err()
                    || packets.send(packet).await.is_err()
                {
                    break;
                }
            }
        });
        'call: loop {
            let wake = loop {
                match rtc.poll_output().expect("output") {
                    Output::Timeout(wake) => break wake,
                    Output::Transmit(packet) => {
                        let contents: &[u8] = &packet.contents;
                        let length = u16::try_from(contents.len()).expect("length");
                        let framed = [&length.to_be_bytes(), contents].concat();
                        if writer.write_all(&framed).await.is_err() {
                            break 'call;
                        }
                    }
                    Output::Event(Event::ChannelData(data)) => {
                        if data.data == b"hang up" {
                            break 'call;
                        }
                        // Binary, as the provider may choose either form.
                        rtc.channel(data.id)
                            .expect("channel")
                            .write(true, &data.data)
                            .expect("echo");
                    }
                    Output::Event(Event::MediaData(media)) => {
                        rtc.writer(media.mid)
                            .expect("writer")
                            .write(media.pt, Instant::now(), media.time, media.data)
                            .expect("audio");
                    }
                    Output::Event(_) => {}
                }
            };
            tokio::select! {
                packet = received.recv() => {
                    let Some(packet) = packet else { break };
                    let packet = Receive::new(Protocol::Tcp, client, address, &packet)
                        .expect("packet");
                    rtc.handle_input(Input::Receive(Instant::now(), packet)).expect("input");
                }
                () = tokio::time::sleep_until(wake.into()) => {}
            }
            rtc.handle_input(Input::Timeout(Instant::now()))
                .expect("time");
        }
        reading.abort();
    });
    (answer, task)
}

async fn within<T>(future: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(10), future)
        .await
        .expect("bridge progress")
}

async fn phase(media: &mut Media, expected: Phase) {
    within(media.phase.wait_for(|phase| *phase == expected))
        .await
        .expect("bridge phase");
}

#[tokio::test]
async fn a_call_carries_events_and_sound_both_ways_then_reports_its_end() {
    let offer = Offer::new().expect("offer");
    let (answer, server) = provider(offer.sdp()).await;
    let bridge = offer
        .connect(&answer, true, |_| Route::Direct)
        .expect("connected bridge");
    let mut media = bridge.attach().expect("media");
    assert!(bridge.attach().is_none(), "one browser connection only");
    phase(&mut media, Phase::Ready).await;

    for text in ["{\"n\":1}", "{\"n\":2}", "{\"n\":3}"] {
        media.commands.send(text.into()).await.expect("command");
    }
    for text in ["{\"n\":1}", "{\"n\":2}", "{\"n\":3}"] {
        assert_eq!(within(media.events.recv()).await.as_deref(), Some(text));
    }

    let microphone = media.microphone.clone();
    let speaking = tokio::spawn(async move {
        let mut at = 0_u32;
        loop {
            let frame: Vec<u8> = (0..FRAME_SAMPLES)
                .flat_map(|_| {
                    at += 1;
                    let turn = f64::from(at) * 440.0 / f64::from(SAMPLE_RATE);
                    (((turn * std::f64::consts::TAU).sin() * 8_000.0) as i16).to_le_bytes()
                })
                .collect();
            if microphone.send(frame).await.is_err() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    });
    loop {
        let frame = within(media.audio.recv()).await.expect("audio");
        assert_eq!(frame.len(), FRAME_BYTES);
        let loudest = frame
            .chunks_exact(2)
            .map(|bytes| i16::from_le_bytes([bytes[0], bytes[1]]).unsigned_abs())
            .max();
        if loudest > Some(4_000) {
            break;
        }
    }
    speaking.abort();

    media
        .commands
        .send("hang up".into())
        .await
        .expect("command");
    phase(&mut media, Phase::Failed(BridgeError::Closed)).await;
    server.await.expect("provider");
}

#[tokio::test]
async fn events_that_arrive_before_the_browser_are_kept() {
    let offer = Offer::new().expect("offer");
    let (answer, server) = provider(offer.sdp()).await;
    let bridge = offer
        .connect(&answer, true, |_| Route::Direct)
        .expect("connected bridge");
    let commands = bridge
        .media
        .lock()
        .expect("media")
        .as_ref()
        .expect("waiting media")
        .commands
        .clone();
    commands.send("early".into()).await.expect("command");
    tokio::time::sleep(Duration::from_millis(500)).await;
    let mut media = bridge.attach().expect("media");
    assert_eq!(*media.phase.borrow(), Phase::Ready);
    assert_eq!(within(media.events.recv()).await.as_deref(), Some("early"));
    bridge.close();
    assert_eq!(within(media.events.recv()).await, None);
    server.abort();
}

#[tokio::test]
async fn an_unusable_proxy_is_reported_and_the_server_is_never_contacted_directly() {
    let refused = TcpListener::bind("127.0.0.1:0").await.expect("listener");
    let port = refused.local_addr().expect("address").port();
    drop(refused);
    for unavailable in [true, false] {
        let offer = Offer::new().expect("offer");
        let (answer, server) = provider(offer.sdp()).await;
        let bridge = offer
            .connect(&answer, true, |_| {
                if unavailable {
                    Route::Unavailable
                } else {
                    Route::Proxy(crate::proxy_tunnel::ProxyConfig {
                        kind: crate::proxy_tunnel::ProxyKind::Http,
                        host: "127.0.0.1".into(),
                        port,
                        username: String::new(),
                        password: String::new(),
                    })
                }
            })
            .expect("bridge");
        // A browser that connects late still learns why.
        tokio::time::sleep(Duration::from_millis(200)).await;
        let mut media = bridge.attach().expect("media");
        phase(&mut media, Phase::Failed(BridgeError::Proxy)).await;
        assert!(
            !server.is_finished(),
            "still waiting for a first connection"
        );
        server.abort();
    }
}

#[tokio::test]
async fn an_abandoned_browser_side_ends_the_provider_connection() {
    let offer = Offer::new().expect("offer");
    let (answer, server) = provider(offer.sdp()).await;
    let bridge = offer
        .connect(&answer, true, |_| Route::Direct)
        .expect("connected bridge");
    let mut media = bridge.attach().expect("media");
    phase(&mut media, Phase::Ready).await;
    drop(media);
    within(server).await.expect("provider saw the end");
}

#[test]
fn only_reachable_passive_tcp_servers_are_used_and_ipv4_comes_first() {
    let line = |rest: &str| format!("a=candidate:{rest}\r\n");
    let answer = [
        line("1 1 udp 21 192.0.2.1 3478 typ host"),
        line("2 1 tcp 16 192.0.2.3 9 typ host tcptype active"),
        line("3 1 tcp 16 192.0.2.4 0 typ host tcptype passive"),
        line("4 2 tcp 16 192.0.2.5 443 typ host tcptype passive"),
        line("5 1 tcp 16 192.0.2.6 443 typ host"),
        line("6 1 tcp 16 name.invalid 443 typ host tcptype passive"),
        line("7 1 tcp 16 127.0.0.1 8848 typ host tcptype passive"),
        line("8 1 tcp 16 ::ffff:127.0.0.1 8848 typ host tcptype passive"),
        line("9 1 tcp 16 169.254.169.254 80 typ host tcptype passive"),
        line("10 1 tcp 16 0.0.0.0 443 typ host tcptype passive"),
        line("11 1 tcp 16 fe80::1 443 typ host tcptype passive"),
        line("12 1 tcp 16 2001:db8::1 443 typ host tcptype passive"),
        line("13 1 TCP 16 192.0.2.2 443 typ host tcptype passive ufrag x"),
        line("14"),
    ]
    .concat();
    assert_eq!(
        tcp_servers(&answer, false),
        [
            "192.0.2.2:443".parse().expect("IPv4"),
            "[2001:db8::1]:443".parse().expect("IPv6"),
        ]
    );
    let local = line("1 1 tcp 16 127.0.0.1 8848 typ host tcptype passive");
    assert_eq!(tcp_servers(&local, true).len(), 1);
}

/// The public routes, from starting a call to losing access to it.
#[tokio::test]
async fn the_media_socket_starts_with_ready_and_ends_the_call_when_access_is_revoked() {
    use super::super::StartOutcome;
    use cccc_contracts::codex_voice::{VoiceApplicationContext, VoiceCallMode, VoiceProvider};
    use futures_util::{SinkExt, StreamExt};
    use serde_json::{Value, json};
    use tokio_tungstenite::tungstenite::{Error, Message, client::IntoClientRequest};

    let temp = tempfile::tempdir().expect("temporary home");
    let home = cccc_core::HomeLayout::from_path(temp.path().join("home")).expect("home");
    home.initialize().expect("home");
    let signalling = axum::Router::new().route(
        "/realtime/calls",
        axum::routing::post(|axum::Json(body): axum::Json<Value>| async move {
            let (answer, _server) = provider(body["sdp"].as_str().expect("offer")).await;
            (axum::http::StatusCode::CREATED, answer)
        }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("signalling");
    let base_url = format!("http://{}", listener.local_addr().expect("address"));
    let signalling = tokio::spawn(async move { axum::serve(listener, signalling).await });
    let auth_path = temp.path().join("auth.json");
    std::fs::write(
        &auth_path,
        r#"{"tokens":{"access_token":"fixture","account_id":"fixture"}}"#,
    )
    .expect("sign-in fixture");
    let (shutdown, _) = tokio::sync::broadcast::channel(1);
    let (router, _, _, state) = crate::app_with_shutdown(
        home.clone(),
        shutdown,
        crate::WebMode::Normal,
        None,
        crate::LiveBinding {
            host: "127.0.0.1".into(),
            port: 0,
        },
        "bridge-fixture".into(),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("Web");
    let address = listener.local_addr().expect("address");
    let web = tokio::spawn(async move { axum::serve(listener, router).await });
    let token = cccc_core::access_tokens::AccessTokenStore::new(home.clone())
        .expect("tokens")
        .create("owner", vec![], true, None)
        .expect("owner")
        .token;

    for body in [
        json!({"client_session_id":"x", "transport":"bridge", "offer_sdp":"v=0"}),
        json!({"client_session_id":"x", "transport":"bridge", "provider":"grok"}),
        json!({"client_session_id":"x", "transport":"udp", "offer_sdp":"v=0"}),
        json!({"client_session_id":"x"}),
    ] {
        let status = reqwest::Client::new()
            .post(format!("http://{address}/api/v1/codex_voice/calls"))
            .bearer_auth(&token)
            .json(&body)
            .send()
            .await
            .expect("start")
            .status();
        assert_eq!(status, 400, "{body}");
    }

    let config = cccc_daemon::experimental_codex_voice::RealtimeCallConfig {
        provider: VoiceProvider::Codex,
        grok_executable: None,
        auth_path,
        base_url,
        voice: "cove".into(),
        preferences: Default::default(),
        application_context: Some(
            VoiceApplicationContext::new_with_mode(
                "training".into(),
                "Play the customer.".into(),
                VoiceCallMode::Persona,
            )
            .expect("context"),
        ),
    };
    let StartOutcome::Started(started) = state
        .codex_voice
        .start_with_realtime(&home, "bridged", "", config)
        .await
        .expect("call")
    else {
        panic!("a new call");
    };
    let info = started.session.info();
    assert!(info.bridged && started.answer_sdp.is_empty());
    drop(started);
    let connect = || {
        let mut request = format!(
            "ws://{address}/api/v1/codex_voice/calls/{}/media",
            info.generation
        )
        .into_client_request()
        .expect("request");
        request.headers_mut().insert(
            "Authorization",
            format!("Bearer {token}").parse().expect("header"),
        );
        tokio_tungstenite::connect_async(request)
    };
    let (mut socket, _) = connect().await.expect("media socket");
    let Err(Error::Http(second)) = connect().await else {
        panic!("a second media socket must be refused");
    };
    assert_eq!(second.status(), 409);

    let first = within(socket.next()).await.expect("frame").expect("frame");
    assert_eq!(
        first,
        Message::Text(r#"{"type":"cccc.bridge_ready"}"#.into())
    );
    socket
        .send(Message::Text(r#"{"type":"echo"}"#.into()))
        .await
        .expect("command");
    socket
        .send(Message::Binary(vec![0; FRAME_BYTES].into()))
        .await
        .expect("sound");
    let (mut event, mut sound) = (false, false);
    while !(event && sound) {
        match within(socket.next()).await.expect("frame").expect("frame") {
            Message::Text(text) => event |= text.as_str() == r#"{"type":"echo"}"#,
            Message::Binary(frame) => sound |= frame.len() == FRAME_BYTES,
            other => panic!("unexpected {other:?}"),
        }
        socket
            .send(Message::Binary(vec![0; FRAME_BYTES].into()))
            .await
            .expect("sound");
    }
    // Without `/events`, losing the authorization must still end the call here.
    let tokens = cccc_core::access_tokens::AccessTokenStore::new(home.clone()).expect("tokens");
    tokens
        .create("another owner", vec![], true, None)
        .expect("another owner");
    tokens
        .delete(&cccc_core::access_tokens::token_id(&token))
        .expect("revoke");
    within(async {
        while let Some(message) = socket.next().await {
            message.expect("a complete close handshake");
        }
    })
    .await;
    within(async {
        while state.codex_voice.current().await.call.is_some() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    web.abort();
    signalling.abort();
}
