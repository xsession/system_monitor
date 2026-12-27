//! Claude, through Anthropic's own library.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::Duration;

use anthropic::Client;
use anthropic::types::beta::messages::{
    BetaCacheControlEphemeral, BetaContentBlockDelta, BetaEffortLevel, BetaFallbacksParam, BetaMessage,
    BetaMessageParam, BetaMessageStreamEvent, BetaOutputConfig, BetaStopReason, BetaThinkingConfigAdaptive,
    BetaThinkingDisplayMode, BetaTool, BetaToolInputSchema, MessageCreateParams,
};
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

use super::llm::{Answer, Call, Piece, Reply, Settings, Talk};
use super::tools::Tool;

const LONGEST_ANSWER: i64 = 64_000;

pub struct Claude {
    client: Client,
    runtime: tokio::runtime::Runtime,
    model: String,
    effort: BetaEffortLevel,
    system: String,
    /// Only ever added to: Claude checks that what it thought still belongs to the same conversation.
    messages: Vec<Value>,
}

impl Claude {
    pub fn new(s: &Settings, system: String) -> Result<Self> {
        // Without a key here, the library looks for the usual variable and for a sign-in.
        let client = if s.claude_key.is_empty() { Client::from_env() } else { Client::new(s.claude_key.as_str()) };
        Self::with(client.context("could not set up Claude")?, s, system)
    }

    fn with(client: Client, s: &Settings, system: String) -> Result<Self> {
        Ok(Self {
            client,
            runtime: tokio::runtime::Builder::new_current_thread().enable_all().build()?,
            model: s.claude_model.clone(),
            effort: match s.effort.as_str() {
                "low" => BetaEffortLevel::Low,
                "high" => BetaEffortLevel::High,
                _ => BetaEffortLevel::Medium,
            },
            system,
            messages: Vec::new(),
        })
    }

    fn request(&self, tools: &[&Tool]) -> Result<MessageCreateParams> {
        let messages: Vec<_> = self.messages.iter().cloned().map(BetaMessageParam::from_raw).collect();
        let mut p = MessageCreateParams::new(self.model.as_str(), messages, LONGEST_ANSWER)
            .system(self.system.as_str())
            .thinking(BetaThinkingConfigAdaptive::new().display(BetaThinkingDisplayMode::Summarized))
            .output_config(BetaOutputConfig::new().effort(self.effort.clone()))
            .cache_control(BetaCacheControlEphemeral::new());
        // If the model declines, another one answers. Haiku has none for that.
        if !self.model.contains("haiku") {
            p = p.add_beta("server-side-fallback-2026-07-01").fallbacks(BetaFallbacksParam::Default);
        }
        for t in tools {
            p = p
                .add_tool(BetaTool::new(t.name, BetaToolInputSchema::try_from(t.schema())?).description(t.description));
        }
        Ok(p)
    }
}

/// None if the user stopped it.
async fn receive(
    client: &Client,
    request: MessageCreateParams,
    stop: &AtomicBool,
    tell: &mut dyn FnMut(Piece),
) -> Result<Option<BetaMessage>> {
    let whole = async {
        let mut stream = client.beta().messages().create_stream(request).accumulate().await?;
        let (mut text, mut thought) = (String::new(), String::new());
        while let Some(event) = stream.try_next().await? {
            if let Some(t) = event.text_delta() {
                text += t;
                tell(Piece::Text(text.clone()));
            } else if let BetaMessageStreamEvent::ContentBlockDelta(e) = &event
                && let BetaContentBlockDelta::Thinking(t) = &e.delta
            {
                thought += &t.thinking;
                tell(Piece::Thought(thought.clone()));
            }
        }
        anyhow::Ok(stream.final_message().await?)
    };
    let stopped = async {
        while !stop.load(Relaxed) {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    };
    tokio::select! {
        m = whole => m.map(Some),
        () = stopped => Ok(None),
    }
}

/// The blocks of a reply as they may be sent back.
fn to_send_back(message: BetaMessage, with_calls: bool) -> Vec<Value> {
    let v = json!(BetaMessageParam::from(message));
    let blocks = v["content"].as_array().cloned().unwrap_or_default();
    // What a model thought and called before another one took over does not count.
    let taken_over = blocks.iter().rposition(|b| b["type"] == "fallback").unwrap_or(0);
    let kept = |(i, b): &(usize, Value)| match b["type"].as_str() {
        Some("text") => b["text"].as_str().is_some_and(|t| !t.trim().is_empty()),
        Some("tool_use") => with_calls && *i >= taken_over,
        Some("thinking" | "redacted_thinking") => *i >= taken_over,
        _ => true,
    };
    blocks.into_iter().enumerate().filter(kept).map(|(_, b)| b).collect()
}

impl Talk for Claude {
    fn user(&mut self, text: &str) {
        self.messages.push(json!({ "role": "user", "content": text }));
    }

    fn answers(&mut self, answers: Vec<(Call, Answer)>) {
        let one = |(call, (text, failed)): (Call, Answer)| json!({ "type": "tool_result", "tool_use_id": call.id, "content": text, "is_error": failed });
        let all: Vec<Value> = answers.into_iter().map(one).collect();
        self.messages.push(json!({ "role": "user", "content": all }));
    }

    fn ask(&mut self, tools: &[&Tool], stop: &Arc<AtomicBool>, tell: &mut dyn FnMut(Piece)) -> Result<Reply> {
        let mut reply = Reply::default();
        loop {
            let request = self.request(tools)?;
            let got = self.runtime.block_on(receive(&self.client, request, stop, tell));
            let Some(message) = got.map_err(explain)? else { return Ok(reply) };
            reply.text += &message.text();
            if message.model.as_str() != self.model && message.content.iter().any(|b| b.kind() == "fallback") {
                reply.note = Some(format!("{} declined, so {} answered.", self.model, message.model));
            }
            let reason = message.stop_reason.clone();
            match reason {
                Some(BetaStopReason::Refusal) => {
                    // The question goes too, or it would be declined again with the next one.
                    if self.messages.last().is_some_and(|m| m["content"].is_string()) {
                        self.messages.pop();
                    }
                    bail!("Claude declined to answer this. Ask in another way, or begin a new chat.");
                }
                Some(BetaStopReason::SchemaEnforcementFailed) => bail!("Claude's answer was not usable. Ask again."),
                Some(BetaStopReason::MaxTokens) => reply.cut = true,
                _ => {}
            }
            let uses_tools = reason == Some(BetaStopReason::ToolUse);
            if uses_tools {
                let calls = message.tool_uses().map(|c| Call {
                    id: c.id.clone(),
                    name: c.name.clone(),
                    arguments: json!(c)["input"].clone(),
                });
                reply.calls = calls.collect();
            }
            let blocks = to_send_back(message, uses_tools);
            if !blocks.is_empty() {
                self.messages.push(json!({ "role": "assistant", "content": blocks }));
            }
            if reason != Some(BetaStopReason::PauseTurn) {
                return Ok(reply);
            }
        }
    }
}

/// Say what the user can do about the usual errors.
fn explain(e: anyhow::Error) -> anyhow::Error {
    let said = format!("{e:#}");
    let has = |parts: &[&str]| parts.iter().any(|p| said.contains(p));
    let help = if has(&["no credential", "authentication_error", "invalid_grant", "401"]) {
        "Claude needs a sign-in (`ant auth login`) or an API key in the model settings."
    } else if has(&["credit balance"]) {
        "Your organization has no credits left for the Claude API."
    } else if has(&["prompt is too long", "context window"]) {
        "The chat has become too long for the model. Begin a new one."
    } else {
        return e;
    };
    anyhow::anyhow!("{help} ({said})")
}

#[cfg(test)]
mod tests {
    use super::*;
    use anthropic::transport::mock::MockHttpClient;

    fn claude(mock: &MockHttpClient) -> Claude {
        Claude::with(mock.client(), &Settings::default(), "Rules".into()).unwrap()
    }

    fn reply(content: Value, reason: &str) -> BetaMessage {
        serde_json::from_value(json!({
            "id": "msg_1", "type": "message", "role": "assistant", "model": "claude-opus-5-6", "content": content,
            "stop_reason": reason, "stop_sequence": null, "usage": { "input_tokens": 1, "output_tokens": 1 },
        }))
        .unwrap()
    }

    #[test]
    fn a_tool_turn_goes_back_as_it_came() {
        let mock = MockHttpClient::new();
        let first = json!([
            { "type": "thinking", "thinking": "hm", "signature": "sig" },
            { "type": "text", "text": "I look." },
            { "type": "tool_use", "id": "toolu_1", "name": "overview", "input": {} },
        ]);
        mock.push_message_stream(reply(first.clone(), "tool_use"));
        mock.push_message_stream(reply(json!([{ "type": "text", "text": "All fine." }]), "end_turn"));
        let mut c = claude(&mock);
        let tools = [super::super::tools::find("overview").unwrap()];
        let stop = Arc::default();
        c.user("How is it?");
        let mut heard = Vec::new();
        let r = c.ask(&tools, &stop, &mut |p| heard.push(matches!(p, Piece::Text(t) if t == "I look."))).unwrap();
        assert!(heard.contains(&true));
        assert_eq!((r.text.as_str(), r.calls.len(), &r.calls[0].arguments), ("I look.", 1, &json!({})));
        c.answers(vec![(r.calls[0].clone(), ("{}".into(), false))]);
        assert_eq!(c.ask(&tools, &stop, &mut |_| {}).unwrap().text, "All fine.");
        let sent: Value = json!(c.request(&tools).unwrap());
        assert_eq!(sent["messages"][1]["content"], first);
        assert_eq!(sent["messages"][2]["content"][0]["tool_use_id"], "toolu_1");
        assert_eq!(
            (&sent["thinking"]["type"], &sent["output_config"]["effort"]),
            (&json!("adaptive"), &json!("medium"))
        );
        assert_eq!((&sent["fallbacks"], sent.get("temperature")), (&json!("default"), None));
        assert_eq!(mock.requests().len(), 2);
    }

    #[test]
    fn cut_and_declined_answers_run_nothing() {
        let mock = MockHttpClient::new();
        let call = json!([{ "type": "text", "text": "So" }, { "type": "tool_use", "id": "t", "name": "test_start", "input": {} }]);
        mock.push_message_stream(reply(call, "max_tokens"));
        mock.push_message_stream(reply(json!([]), "refusal"));
        let mut c = claude(&mock);
        c.user("Go");
        let r = c.ask(&[], &Arc::default(), &mut |_| {}).unwrap();
        assert!(r.cut && r.calls.is_empty());
        assert_eq!(c.messages[1]["content"], json!([{ "type": "text", "text": "So" }]));
        c.user("Bad");
        assert!(c.ask(&[], &Arc::default(), &mut |_| {}).unwrap_err().to_string().contains("declined"));
        assert_eq!(c.messages.len(), 2);
    }

    #[test]
    fn what_came_before_a_fallback_is_dropped() {
        let m = reply(
            json!([
                { "type": "thinking", "thinking": "a", "signature": "s" },
                { "type": "tool_use", "id": "t", "name": "overview", "input": {} },
                { "type": "fallback", "from": { "model": "claude-opus-5-6" }, "to": { "model": "claude-opus-4-8" }, "trigger": { "type": "refusal", "category": null } },
                { "type": "text", "text": "Hello" },
            ]),
            "end_turn",
        );
        let kinds: Vec<_> = to_send_back(m, true).iter().map(|b| b["type"].clone()).collect();
        assert_eq!(kinds, ["fallback", "text"]);
    }
}
