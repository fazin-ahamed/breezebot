// Rig owns the tool conversation. Only Bot::call_provider may send a paid request.
use crate::*;
use rig_agent::run::{
    AgentRun, AgentRunStep, ExecCall, ModelTurn, ModelTurnOutcome, PendingToolCall, TurnPolicy,
};
use rig_core::{
    completion::{CompletionRequest, ToolDefinition},
    decision::{DecisionRequest, Question},
    message::{Message, ToolChoice, ToolName},
    providers::openai::{OpenAIConfig, responses_api::wire::Responses},
    tool::{ToolOutput, ToolResult},
    wire::{Body, Encoded, Mode, Wire, WireFrame, decode_reply},
};

fn payload(encoded: Encoded) -> Result<Value> {
    let Body::Bytes(bytes) = encoded.request.into_body() else {
        anyhow::bail!("expected JSON")
    };
    Ok(serde_json::from_slice(&bytes)?)
}

impl Bot {
    pub async fn decisions(&self, input: String, questions: Vec<Question>) -> Result<Value> {
        let wire = OpenAIConfig::new("unused").decisions("gpt-6-luna");
        let request = DecisionRequest::new(input, questions);
        let params = payload(wire.encode(request, Mode::Unary)?)?;
        self.call_provider(&params, "decision").await
    }
}

pub enum Step {
    Complete(String),
    Read(ExecCall),
}

pub struct Session {
    run: AgentRun,
    wire: Responses,
}

impl Session {
    pub fn new(params: &mut Value) -> Result<Self> {
        let input = params["input"].take();
        let mut messages = input
            .as_array()
            .context("expected messages")?
            .iter()
            .map(|row| {
                let text = row["content"].as_str().context("expected text")?;
                match s(&row["role"]) {
                    "user" => Ok(Message::user(text)),
                    "assistant" => Ok(Message::assistant(text)),
                    _ => anyhow::bail!("unexpected role"),
                }
            })
            .collect::<Result<Vec<_>>>()?;
        let run = AgentRun::new(messages.pop().context("missing prompt")?)
            .with_history(messages)
            .max_turns(7)
            .max_invalid_tool_call_retries(0);
        // This codec never does IO. Keep the real credential in the budgeted transport.
        let wire = Responses::new(OpenAIConfig::new("unused"), s(&params["model"]))
            .with_store(false)
            .with_strict_tools();
        Ok(Self { run, wire })
    }

    pub async fn step(&mut self, bot: &Bot, params: &Value, feature: &str) -> Result<Step> {
        let AgentRunStep::CallModel {
            prompt,
            history,
            turn,
        } = self.run.next_step()?
        else {
            anyhow::bail!("expected a model turn")
        };
        let choice = match params["tool_choice"].as_str() {
            Some("none") => ToolChoice::None,
            _ if params["tool_choice"].is_object() => ToolChoice::Specific {
                function_names: vec![ToolName::new(s(&params["tool_choice"]["name"]))?],
            },
            _ => ToolChoice::Auto,
        };
        let mut defs = Vec::new();
        if choice != ToolChoice::None {
            for def in params["tools"].as_array().context("missing tool list")? {
                defs.push(Arc::new(ToolDefinition::new(
                    ToolName::new(s(&def["name"]))?,
                    s(&def["description"]),
                    def["parameters"].clone(),
                )));
            }
        }
        let policy = TurnPolicy::new(
            defs.iter().map(|d| d.name.to_string()).collect(),
            Some(choice.clone()),
            None,
        )?;
        self.run.advertise_tools(turn, defs.clone());
        let request = CompletionRequest::new((*prompt).clone())
            .messages(history)
            .tools(defs);
        let mut payload = payload(self.wire.encode(request.clone(), Mode::Unary)?)?;
        // Preserve the existing request controls, including encrypted reasoning replay.
        for (key, value) in params.as_object().context("request")? {
            if !matches!(key.as_str(), "input" | "tools" | "model" | "store") {
                payload[key] = value.clone();
            }
        }
        if choice == ToolChoice::None {
            for key in ["tools", "tool_choice", "parallel_tool_calls"] {
                payload.as_object_mut().unwrap().remove(key);
            }
        }
        // Plain user text needs no content-part envelope. Preserve native items,
        // annotations, call IDs and encrypted reasoning verbatim.
        for row in payload["input"]
            .as_array_mut()
            .context("expected input items")?
        {
            if row["role"] == "user"
                && row["type"] == "message"
                && row["content"]
                    .as_array()
                    .is_some_and(|parts| parts.len() == 1)
                && row["content"][0]["type"] == "input_text"
                && row["content"][0]["text"].is_string()
            {
                row["content"] = row["content"][0]["text"].take();
                row.as_object_mut().unwrap().remove("type");
            }
        }
        let response = bot.call_provider(&payload, feature).await?;
        drop(payload);
        bot.metric(feature);
        if response["status"] == "incomplete" {
            return Ok(Step::Complete(tools::response_text(&response)?));
        }
        ensure!(response["status"] == "completed", "incomplete model turn");
        let decoded = decode_reply(
            &self.wire,
            &request,
            Mode::Unary,
            [WireFrame::Bytes(serde_json::to_vec(&response)?)],
        )?;
        ensure!(
            decoded.tool_calls().count() <= 1,
            "unexpected parallel calls"
        );
        // The native replay items already hold everything the next turn needs.
        // Avoid retaining a second copy of every raw provider document.
        let mut turn = ModelTurn::from_response(decoded, policy);
        turn.raw = Value::Null;
        let outcome = self.run.model_response(turn)?;
        ensure!(
            matches!(outcome, ModelTurnOutcome::Continue { .. }),
            "unavailable tool"
        );
        match self.run.next_step()? {
            AgentRunStep::Done(_) => {
                if params["reasoning"]["summary"] == "auto" {
                    stream::capture(&response);
                }
                Ok(Step::Complete(tools::response_text(&response)?))
            }
            AgentRunStep::CallTools { mut calls } if calls.len() == 1 => {
                let Some(PendingToolCall::Execute(call)) = calls.pop() else {
                    anyhow::bail!("invalid tool arguments")
                };
                Ok(Step::Read(call))
            }
            _ => anyhow::bail!("unexpected agent step"),
        }
    }

    pub fn answer(&mut self, call: ExecCall, result: String) -> Result<()> {
        self.run
            .answer(call.answer(ToolResult::success(ToolOutput::text(result))))?;
        Ok(())
    }
}
