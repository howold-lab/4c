use super::*;

#[tokio::test]
async fn bailian_waits_for_admission_streams_pcm_and_keeps_late_final_results() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let endpoint = format!("ws://{}", listener.local_addr().expect("address"));
    let server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.expect("accept");
        let mut socket =
            tokio_tungstenite::accept_hdr_async(stream, |request: &Request, response: Response| {
                assert_eq!(
                    request.headers()["authorization"],
                    "Bearer test-bailian-key"
                );
                Ok(response)
            })
            .await
            .expect("upgrade");
        let start: Value = serde_json::from_str(
            socket
                .next()
                .await
                .expect("start")
                .expect("frame")
                .to_text()
                .expect("json"),
        )
        .expect("start json");
        assert_eq!(start["header"]["action"], "run-task");
        assert_eq!(start["payload"]["model"], "fun-asr-realtime");
        assert_eq!(start["payload"]["parameters"]["sample_rate"], 16000);
        let task = start["header"]["task_id"].as_str().expect("task id");
        socket
            .send(Message::Text(
                json!({"header":{"task_id":task,"event":"task-started"}})
                    .to_string()
                    .into(),
            ))
            .await
            .expect("admit");
        assert_eq!(
            socket
                .next()
                .await
                .expect("audio")
                .expect("frame")
                .into_data()
                .len(),
            6400
        );
        socket
            .send(bailian_sentence(task, 1, "你好", true))
            .await
            .expect("final sentence");
        socket
            .send(bailian_sentence(task, 1, "你好", true))
            .await
            .expect("duplicate sentence");
        assert_eq!(
            socket
                .next()
                .await
                .expect("tail")
                .expect("frame")
                .into_data()
                .len(),
            2
        );
        let stop: Value = serde_json::from_str(
            socket
                .next()
                .await
                .expect("stop")
                .expect("frame")
                .to_text()
                .expect("json"),
        )
        .expect("stop json");
        assert_eq!(stop["header"]["action"], "finish-task");
        assert_eq!(stop["header"]["task_id"], task);
        socket
            .send(bailian_sentence(task, 2, "世界", true))
            .await
            .expect("late final");
        socket
            .send(Message::Text(
                json!({"header":{"task_id":task,"event":"task-finished"}})
                    .to_string()
                    .into(),
            ))
            .await
            .expect("finished");
    });
    let opened = connection::connect_at(
        Provider::Bailian,
        config("test-bailian-key"),
        "zh-CN",
        &endpoint,
    )
    .await
    .expect("connect");
    let (_temp, home) = home();
    let mut active = active::Active::from_opened(
        &home,
        &json!({"session_id":"session-test","capture_mode":"prompt","dispatch_target":"composer"}),
        opened,
    )
    .expect("active");
    active.audio(&vec![0; 6402]).await.expect("send PCM");
    let mut finals = Vec::new();
    for _ in 0..2 {
        let message = active
            .reader
            .next()
            .await
            .expect("response")
            .expect("frame");
        finals.extend(active.receive(message).expect("parse"));
    }
    assert_eq!(
        finals.len(),
        1,
        "a repeated final sentence must not duplicate input"
    );
    active.stop(json!(9)).await.expect("finish");
    while !active.completed {
        let message = active
            .reader
            .next()
            .await
            .expect("response")
            .expect("frame");
        finals.extend(active.receive(message).expect("parse"));
    }
    assert_eq!(finals.len(), 2);
    assert_eq!(active.transcript.text(), "你好\n世界");
    assert_eq!(
        active.transcript.final_event(&active.model, true, json!(9))["partial"],
        false
    );
    assert!(
        !active.persist,
        "direct dictation must not create meeting artifacts"
    );
    server.await.expect("server");
}

fn bailian_sentence(task: &str, id: u64, text: &str, finalized: bool) -> Message {
    Message::Text(json!({"header":{"task_id":task,"event":"result-generated"},"payload":{"output":{"sentence":{
        "sentence_id":id,"begin_time":id*100,"end_time":id*100+80,"text":text,"sentence_end":finalized
    }}}}).to_string().into())
}

async fn admit(
    listener: &tokio::net::TcpListener,
) -> (
    tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>,
    String,
) {
    let (stream, _) = listener.accept().await.expect("accept");
    let mut socket = tokio_tungstenite::accept_async(stream)
        .await
        .expect("upgrade");
    let start: Value = serde_json::from_str(
        socket
            .next()
            .await
            .expect("start")
            .expect("frame")
            .to_text()
            .expect("json"),
    )
    .expect("start json");
    let task = start["header"]["task_id"]
        .as_str()
        .expect("task id")
        .to_owned();
    socket
        .send(Message::Text(
            json!({"header":{"task_id":task,"event":"task-started"}})
                .to_string()
                .into(),
        ))
        .await
        .expect("admit");
    (socket, task)
}

#[tokio::test]
async fn a_busy_provider_resumes_on_a_new_task_with_the_unfinalized_audio_replayed() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let endpoint = format!("ws://{}", listener.local_addr().expect("address"));
    let server = tokio::spawn(async move {
        let (mut first, task) = admit(&listener).await;
        for _ in 0..2 {
            assert_eq!(
                first
                    .next()
                    .await
                    .expect("audio")
                    .expect("frame")
                    .into_data()
                    .len(),
                6400
            );
        }
        // Sentence 1 ends at 180 ms (5760 bytes); the rest of the 400 ms is not final.
        first
            .send(bailian_sentence(&task, 1, "你好", true))
            .await
            .expect("final");
        first
            .send(bailian_sentence(&task, 2, "半句", false))
            .await
            .expect("partial");
        first
            .send(Message::Text(
                json!({"header":{"task_id":task,"event":"task-failed","error_code":"INSTANCE_POOL_EXHAUSTED"}})
                    .to_string()
                    .into(),
            ))
            .await
            .expect("busy");
        let (mut second, task) = admit(&listener).await;
        assert_eq!(
            second
                .next()
                .await
                .expect("replay")
                .expect("frame")
                .into_data()
                .len(),
            6400
        );
        assert_eq!(
            second
                .next()
                .await
                .expect("tail")
                .expect("frame")
                .into_data()
                .len(),
            640,
            "only the audio after the last final sentence is replayed"
        );
        let stop: Value = serde_json::from_str(
            second
                .next()
                .await
                .expect("stop")
                .expect("frame")
                .to_text()
                .expect("json"),
        )
        .expect("stop json");
        assert_eq!(stop["header"]["action"], "finish-task");
        // The new task's clock starts at the replayed audio.
        second
            .send(bailian_sentence(&task, 0, "世界", true))
            .await
            .expect("final");
        second
            .send(Message::Text(
                json!({"header":{"task_id":task,"event":"task-finished"}})
                    .to_string()
                    .into(),
            ))
            .await
            .expect("finished");
    });
    let opened = connection::connect_at(Provider::Bailian, config("key"), "zh-CN", &endpoint)
        .await
        .expect("connect");
    let (_temp, home) = home();
    let mut active = active::Active::from_opened(
        &home,
        &json!({"session_id":"busy","capture_mode":"prompt","dispatch_target":"composer"}),
        opened,
    )
    .expect("active");
    active.reconnect_at(Provider::Bailian, config("key"), &endpoint);
    active.audio(&vec![0; 12800]).await.expect("send PCM");
    let mut events = Vec::new();
    let mut stopped = false;
    while !active.completed {
        let message = active
            .reader
            .next()
            .await
            .expect("response")
            .expect("frame");
        match active.receive(message) {
            Ok(more) => events.extend(more),
            Err(error) => {
                assert_eq!(error.code, "external_asr_provider_busy");
                active.recover(error).await.expect("new task");
                active.stop(json!(3)).await.expect("finish");
                stopped = true;
            }
        }
    }
    assert!(stopped, "the busy failure reached the session");
    assert_eq!(active.transcript.text(), "你好\n世界");
    let finals: Vec<_> = events
        .iter()
        .filter(|event| event["type"] == "final")
        .collect();
    assert_eq!(finals.len(), 2);
    assert_eq!(
        finals[1]["start_ms"], 180,
        "replayed audio keeps its place in the recording"
    );
    assert_ne!(finals[0]["segment_id"], finals[1]["segment_id"]);
    let recovered_id = finals[1]["segment_id"].as_str().expect("segment id");
    assert!(
        recovered_id.ends_with("-r1") && !recovered_id.contains('~'),
        "recovered ids must stay in the daemon safe-id charset: {recovered_id}"
    );
    server.await.expect("server");
}

#[test]
fn only_capacity_failures_are_retried() {
    let busy = bailian::parse(
        br#"{"header":{"task_id":"t","event":"task-failed","error_code":"INSTANCE_POOL_EXHAUSTED"}}"#,
        "t",
    )
    .err()
    .expect("busy");
    assert!(retry::transient(&busy));
    assert!(busy.message.contains("INSTANCE_POOL_EXHAUSTED"));
    for code in ["Arrearage", "InvalidApiKey", "Model.NotFound"] {
        let error = bailian::parse(
            format!(
                r#"{{"header":{{"task_id":"t","event":"task-failed","error_code":"{code}"}}}}"#
            )
            .as_bytes(),
            "t",
        )
        .err()
        .expect("failure");
        assert!(!retry::transient(&error), "{code} must stay final");
    }
}
