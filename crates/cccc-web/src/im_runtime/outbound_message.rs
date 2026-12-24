use cccc_contracts::Event;
use cccc_contracts::reply_question::{self, Stored};
use serde_json::Value;

/// Only an option's letter, sent right after its question, is recorded as the
/// answer from an IM chat. A question tells the reader where any other goes.
const ANSWER_IN_WEB: &str = "Answer in CCCC Web under Waiting for you.";

pub(super) fn outbound_text(event: &Event, markdown_bold: bool) -> Option<String> {
    let text = event_text(event)?;
    let sender = sender_label(event);
    Some(if markdown_bold {
        format!("**{sender}**\n\n{text}")
    } else {
        format!("{sender}\n\n{text}")
    })
}

fn event_text(event: &Event) -> Option<String> {
    if event.kind != "system.notify" {
        // Only a question eligible for Waiting for you points there.
        if cccc_core::user_requests::is_request(event)
            && let Stored::Valid(question) = reply_question::stored(&event.data)
        {
            let ids = question
                .options
                .iter()
                .map(|option| option.id.as_str())
                .collect::<Vec<_>>();
            let how = if ids.is_empty() {
                ANSWER_IN_WEB.to_owned()
            } else {
                format!(
                    "Reply with just {}, or answer in CCCC Web under Waiting for you.",
                    ids.join(" / ")
                )
            };
            return Some(format!(
                "{}\n\n{how}",
                question.text_without_reply_instruction()
            ));
        }
        return event
            .data
            .get("text")
            .and_then(Value::as_str)
            .map(str::to_owned);
    }
    let title = string_data(event, "title");
    let message = string_data(event, "text").or_else(|| string_data(event, "message"));
    match (title, message) {
        (Some(title), Some(message)) if title != message => Some(format!("{title}\n{message}")),
        (Some(title), _) => Some(title),
        (None, Some(message)) => Some(message),
        (None, None) => None,
    }
}

fn string_data(event: &Event, key: &str) -> Option<String> {
    event
        .data
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

fn sender_label(event: &Event) -> &str {
    event
        .data
        .get("sender_title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|title| !title.is_empty())
        .unwrap_or(&event.by)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn message(sender_title: Option<Value>) -> Event {
        let mut event = Event::new("chat.message", "group");
        event.by = "actor-id".into();
        event.data.insert("text".into(), json!("result"));
        if let Some(sender_title) = sender_title {
            event.data.insert("sender_title".into(), sender_title);
        }
        event
    }

    #[test]
    fn renders_system_notification_title_and_message() {
        let mut event = Event::new("system.notify", "group");
        event.by = "system".into();
        event.data.insert("title".into(), json!("Build failed"));
        event
            .data
            .insert("message".into(), json!("Check the worker logs."));

        assert_eq!(
            outbound_text(&event, false).as_deref(),
            Some("system\n\nBuild failed\nCheck the worker logs.")
        );
    }

    #[test]
    fn system_notification_accepts_legacy_text_payload() {
        let mut event = Event::new("system.notify", "group");
        event.by = "system".into();
        event
            .data
            .insert("text".into(), json!("Scheduled reminder"));

        assert_eq!(
            outbound_text(&event, true).as_deref(),
            Some("**system**\n\nScheduled reminder")
        );
    }

    #[test]
    fn a_question_says_which_replies_answer_it_from_the_chat() {
        let ask = |options: Value| {
            let input = json!({"v": 1, "prompt": "Ship it?", "options": options});
            let question = reply_question::Question::from_request(&input, "").expect("question");
            let mut event = message(None);
            event.data.extend([
                ("to".into(), json!(["user"])),
                ("message_mode".into(), json!("request_reply")),
                ("text".into(), json!(question.text())),
                ("question".into(), json!(question)),
            ]);
            outbound_text(&event, false).expect("text")
        };
        assert!(
            ask(json!([{"label": "Now"}, {"label": "Later"}])).ends_with(
                "B. Later\n\nReply with just A / B, or answer in CCCC Web under Waiting for you."
            )
        );
        assert!(ask(json!([])).ends_with("Ship it?\n\nAnswer in CCCC Web under Waiting for you."));
    }
}
