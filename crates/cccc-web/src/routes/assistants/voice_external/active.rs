use super::{
    AsrError, config,
    connection::{self, Codec, Socket, Writer},
    retry,
    transcript::{Event, Transcript},
};
use crate::{
    AppState,
    routes::assistants::{voice_segmented_recording::SegmentedPcmRecording, voice_ws_lifecycle},
};
use futures_util::{SinkExt, StreamExt, stream::SplitStream};
use serde_json::{Value, json};
use std::collections::BTreeSet;

pub(super) struct Active {
    pub reader: SplitStream<Socket>,
    pub writer: Writer,
    pub codec: Codec,
    pub transcript: Transcript,
    pub model: String,
    pub session_id: String,
    pub document_path: String,
    pub language: String,
    pub persist: bool,
    pub persisted: BTreeSet<String>,
    pub checkpoint_schedule: super::checkpoint_schedule::CheckpointSchedule,
    pub stopping: bool,
    pub completed: bool,
    pub stop_seq: Value,
    recording: SegmentedPcmRecording,
    pending: Vec<u8>,
    audio_seq: u64,
    reconnect: Option<retry::Reconnect>,
    /// Provider tasks opened after the first; tags their segment ids.
    generation: u32,
    /// Where the current provider task's audio starts on the session timeline.
    offset_ms: u64,
    /// PCM received from the browser, in bytes.
    received: u64,
    /// Audio the current task has not finalized, starting at `replay_start` bytes.
    replay: Vec<u8>,
    replay_start: u64,
}

/// 16000 Hz mono PCM16.
const BYTES_PER_MS: u64 = 32;
/// Unfinalized audio kept for a replay; older audio is given up rather than held.
const REPLAY_LIMIT: usize = 60_000 * BYTES_PER_MS as usize;
const CHUNK: usize = 6400;

impl Active {
    pub async fn start(
        state: &AppState,
        assistant: &Value,
        command: &Value,
    ) -> Result<Self, AsrError> {
        if command["sample_rate"].as_u64().unwrap_or(16000) != 16000 {
            return Err(AsrError::new(
                "unsupported_sample_rate",
                "External ASR requires mono 16000 Hz PCM16",
            ));
        }
        let provider = super::selected(assistant)?;
        let config = config::load(&state.home, provider)?;
        let language = command["language"].as_str().unwrap_or("auto").to_owned();
        let reconnect = retry::Reconnect::new(provider, config);
        let opened = match reconnect.connect(&language).await {
            Err(error) if retry::transient(&error) => reconnect.open(&language).await?,
            opened => opened?,
        };
        let mut active = Self::from_opened(&state.home, command, opened)?;
        active.reconnect = Some(reconnect);
        active.checkpoint_schedule = super::checkpoint_schedule::CheckpointSchedule::new(assistant);
        Ok(active)
    }

    pub(super) fn from_opened(
        home: &cccc_core::HomeLayout,
        command: &Value,
        opened: connection::Opened,
    ) -> Result<Self, AsrError> {
        let language = command["language"].as_str().unwrap_or("auto").to_owned();
        let recording = SegmentedPcmRecording::create(home)?;
        let (writer, reader) = opened.socket.split();
        let session_id = command["session_id"]
            .as_str()
            .filter(|v| !v.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        Ok(Self {
            reader,
            writer,
            codec: opened.codec,
            model: opened.model,
            language,
            session_id,
            document_path: command["document_path"].as_str().unwrap_or_default().into(),
            persist: voice_ws_lifecycle::persists_secretary_artifacts(command),
            persisted: BTreeSet::new(),
            checkpoint_schedule: super::checkpoint_schedule::CheckpointSchedule::new(&Value::Null),
            transcript: Transcript::default(),
            stopping: false,
            completed: false,
            stop_seq: Value::Null,
            recording,
            pending: Vec::new(),
            audio_seq: 0,
            reconnect: None,
            generation: 0,
            offset_ms: 0,
            received: 0,
            replay: Vec::new(),
            replay_start: 0,
        })
    }

    pub fn ready(&self, seq: Value) -> Value {
        json!({"type":"ready","ok":true,"seq":seq,"sample_rate":16000,"audio_transport":"binary_pcm16",
            "model_id":self.model,"backend":"external_provider_asr","provider":self.codec.provider.id(),
            "server_persists_transcript":true})
    }

    pub async fn audio(&mut self, bytes: &[u8]) -> Result<Vec<Value>, AsrError> {
        if self.stopping {
            return Err(AsrError::new(
                "audio_after_stop",
                "Audio received after recording stop",
            ));
        }
        if bytes.len() > 1_048_576 || !bytes.len().is_multiple_of(2) {
            return Err(AsrError::new(
                "invalid_audio",
                "Send even-length PCM16 frames of at most 1 MiB",
            ));
        }
        let boundaries = self.recording.append(bytes).await?;
        self.audio_seq += 1;
        self.remember(bytes);
        self.pending.extend_from_slice(bytes);
        while self.pending.len() >= CHUNK {
            let chunk: Vec<_> = self.pending.drain(..CHUNK).collect();
            connection::send(&mut self.writer, self.codec.audio(&chunk)?).await?;
        }
        Ok(boundaries
            .into_iter()
            .map(|b| {
                json!({"type":"recording_segment_saved","ok":true,
            "seq":self.audio_seq,"segment_index":b.index,"start_ms":b.start_ms,"end_ms":b.end_ms,
            "duration_ms":b.end_ms.saturating_sub(b.start_ms),"bytes":b.bytes})
            })
            .collect())
    }

    pub async fn stop(&mut self, seq: Value) -> Result<(), AsrError> {
        if self.stopping {
            return Err(AsrError::new(
                "recording_already_stopped",
                "Recording stop is already in progress",
            ));
        }
        self.stopping = true;
        self.stop_seq = seq;
        if self.recording.is_empty() {
            self.completed = true;
            return Ok(());
        }
        if !self.pending.is_empty() {
            let bytes = std::mem::take(&mut self.pending);
            connection::send(&mut self.writer, self.codec.audio(&bytes)?).await?;
        }
        connection::send(&mut self.writer, self.codec.finish()?).await
    }

    pub fn receive(
        &mut self,
        message: tokio_tungstenite::tungstenite::Message,
    ) -> Result<Vec<Value>, AsrError> {
        let (event, done) = self.codec.parse(message)?;
        let mut events = match event {
            Event::Update { segments } => {
                let segments: Vec<_> = segments
                    .into_iter()
                    .map(|segment| self.on_timeline(segment))
                    .collect();
                for segment in segments.iter().filter(|segment| segment.finalized) {
                    self.confirm(segment.end_ms);
                }
                self.transcript.apply(segments, &self.model)?
            }
            _ => Vec::new(),
        };
        for event in &mut events {
            event["seq"] = json!(self.audio_seq);
        }
        if done {
            if !self.stopping {
                return Err(AsrError::new(
                    "external_asr_ended",
                    "The ASR provider ended recognition before recording was stopped",
                ));
            }
            self.completed = true;
        }
        Ok(events)
    }

    #[cfg(test)]
    pub(super) fn reconnect_at(
        &mut self,
        provider: super::Provider,
        config: config::Config,
        endpoint: &str,
    ) {
        let mut reconnect = retry::Reconnect::new(provider, config);
        reconnect.endpoint = endpoint.to_owned();
        self.reconnect = Some(reconnect);
    }

    /// Continues the recording on a new provider task after a transient failure,
    /// replaying the audio the failed task had not finalized. Any other failure,
    /// or one past the session's reconnect budget, is returned unchanged.
    pub async fn recover(&mut self, error: AsrError) -> Result<(), AsrError> {
        if self.completed || !retry::transient(&error) {
            return Err(error);
        }
        let Some(reconnect) = self.reconnect.as_mut() else {
            return Err(error);
        };
        if reconnect.used >= retry::SESSION_RECONNECTS {
            return Err(error);
        }
        reconnect.used += 1;
        tracing::info!(
            code = error.code,
            attempt = reconnect.used,
            "external ASR provider failed mid-recording; opening a new task"
        );
        let opened = match reconnect.open(&self.language).await {
            Ok(opened) => opened,
            // A busy provider that stays busy reports its own error; a failed
            // reconnect otherwise reports the failure that started it.
            Err(next) if retry::transient(&next) && next.code != retry::PROVIDER_BUSY => {
                return Err(error);
            }
            Err(next) => return Err(next),
        };
        let (writer, reader) = opened.socket.split();
        let _ = tokio::time::timeout(std::time::Duration::from_secs(1), self.writer.close()).await;
        self.writer = writer;
        self.reader = reader;
        self.codec = opened.codec;
        self.generation += 1;
        self.offset_ms = self.replay_start / BYTES_PER_MS;
        self.transcript.discard_unfinalized();
        self.pending.clear();
        let replay = self.replay.clone();
        let mut chunks = replay.chunks_exact(CHUNK);
        for chunk in chunks.by_ref() {
            connection::send(&mut self.writer, self.codec.audio(chunk)?).await?;
        }
        self.pending.extend_from_slice(chunks.remainder());
        if self.stopping {
            if !self.pending.is_empty() {
                let bytes = std::mem::take(&mut self.pending);
                connection::send(&mut self.writer, self.codec.audio(&bytes)?).await?;
            }
            connection::send(&mut self.writer, self.codec.finish()?).await?;
        }
        Ok(())
    }

    fn remember(&mut self, bytes: &[u8]) {
        self.received += bytes.len() as u64;
        self.replay.extend_from_slice(bytes);
        if self.replay.len() > REPLAY_LIMIT {
            let excess = self.replay.len() - REPLAY_LIMIT;
            self.replay.drain(..excess);
            self.replay_start += excess as u64;
        }
    }

    /// A finalized sentence ending at `end_ms` no longer needs its audio replayed.
    fn confirm(&mut self, end_ms: u64) {
        let end = (end_ms * BYTES_PER_MS).min(self.received);
        if end > self.replay_start {
            let confirmed = usize::try_from(end - self.replay_start)
                .unwrap_or(usize::MAX)
                .min(self.replay.len());
            self.replay.drain(..confirmed);
            self.replay_start += confirmed as u64;
        }
    }

    /// Places a provider segment on the session timeline. Later tasks restart
    /// their clocks and ids, so shift their times and tag their ids. The tag
    /// stays inside the daemon's safe-id charset (`[A-Za-z0-9_.-]` after the
    /// `:` in provider ids is replaced at persistence): a `~` here made every
    /// recovered segment fail `safe_id` and document-mode recording could not
    /// persist after a provider-busy recovery. Provider ids are `b:<digits>`
    /// or `v:<start_ms>`, so `-r{n}` cannot collide with a first-task id.
    fn on_timeline(&self, mut segment: super::transcript::Segment) -> super::transcript::Segment {
        if self.generation > 0 {
            segment.start_ms += self.offset_ms;
            segment.end_ms += self.offset_ms;
            segment.id = format!("{}-r{}", segment.id, self.generation);
        }
        segment
    }

    /// Test-only stand-in for a completed `recover()`: the next provider
    /// task's segments are tagged and shifted as after a real recovery.
    #[cfg(test)]
    pub(super) fn simulate_recovery_for_test(&mut self, generation: u32, offset_ms: u64) {
        self.generation = generation;
        self.offset_ms = offset_ms;
    }
}
