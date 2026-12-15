//! Accept only the public structured answer, never the API envelope or private traces.
use crate::rnmd_ai::Plan;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub const NEMOTRON: &str = "nvidia/nemotron-3.5-super-vl-120b-a12b";
const REASONS: [&str; 6] = ["baseline", "latency", "timeouts", "retries", "compare", "stable"];

pub fn configure(body: &mut Value, model: &str) {
    if !model.eq_ignore_ascii_case(NEMOTRON) { return; }
    // Raw HTTP equivalent of the hosted model's "none" template setting.
    body["chat_template_kwargs"] = json!({"enable_thinking": false});
    body["response_format"] = json!({
        "type":"json_schema",
        "json_schema":{
            "name":"connection_result",
            "strict":true,
            "schema":{
                "type":"object", "additionalProperties":false,
                "required":["parts","gap_ms","reason","explanation"],
                "properties":{
                    "parts":{"type":"integer","minimum":1,"maximum":16},
                    "gap_ms":{"type":"integer","minimum":0,"maximum":15},
                    "reason":{"type":"string","enum": REASONS},
                    "explanation":{"type":"string","description":"One brief Russian user-facing summary of the measured symptom and purpose of the proposed test."}
                }
            }
        }
    });
}

#[derive(Clone, Debug, Serialize)]
pub struct Decision {
    #[serde(flatten)]
    pub plan: Plan,
    pub reason: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub explanation: Option<String>,
    #[serde(skip)]
    pub goal: &'static str,
}

#[derive(Debug)]
pub struct Failure {
    pub message: String,
    pub format: bool,
}
impl From<String> for Failure {
    fn from(message: String) -> Self { Self { message, format: false } }
}
fn invalid(text: impl Into<String>) -> Failure {
    Failure { message: text.into(), format: true }
}

// A display-only summary is never used to set parameters or as a future prompt.
fn public_summary(value: &str, secret: &str) -> Option<String> {
    let lower = value.to_lowercase();
    if value.trim().is_empty() || value.chars().count() > 400
        || (!secret.is_empty() && value.contains(secret))
        || ["nvapi-", "sk-", "bearer ", "authorization", "api_key", "://", "<", ">", "```",
            "reasoning_content", "chain of thought", "analysis:", "thinking:"]
            .iter().any(|needle| lower.contains(*needle))
        || value.chars().any(|c| matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
    {
        return None;
    }
    Some(value.split_whitespace().collect::<Vec<_>>().join(" "))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Fields {
    parts: Value,
    gap_ms: Value,
    reason: Value,
    #[serde(default)]
    explanation: Option<String>,
}

fn decode(text: &str, secret: &str) -> Result<Decision, Failure> {
    let text = text.trim();
    let text = text.strip_prefix("```json").or_else(|| text.strip_prefix("```"))
        .and_then(|v| v.strip_suffix("```")).unwrap_or(text).trim();
    let input: Fields = serde_json::from_str(text).map_err(|e| {
        if e.is_eof() { return invalid("JSON модели оборван до завершения объекта."); }
        if e.is_syntax() {
            return invalid(format!("Некорректный JSON модели. Строка {}, столбец {}.", e.line(), e.column()));
        }
        // Never forward a serde error string. It can contain arbitrary response data.
        if let Ok(Value::Object(obj)) = serde_json::from_str::<Value>(text) {
            for field in ["parts", "gap_ms", "reason"] {
                if !obj.contains_key(field) { return invalid(format!("В ответе нет поля {field}.")); }
            }
            if obj.keys().any(|k| !matches!(k.as_str(), "parts" | "gap_ms" | "reason" | "explanation")) {
                return invalid("В JSON модели есть непредусмотренные поля.");
            }
            if obj.get("explanation").is_some_and(|s| !s.is_null() && !s.is_string()) {
                return invalid("Поле explanation должно быть строкой.");
            }
        }
        invalid("Ожидался один JSON-объект без повторяющихся полей.")
    })?;
    let parts = input.parts.as_u64().ok_or_else(|| invalid("Поле parts должно быть целым числом от 1 до 16."))?;
    let gap = input.gap_ms.as_u64().ok_or_else(|| invalid("Поле gap_ms должно быть целым числом от 0 до 15."))?;
    if !(1..=16).contains(&parts) { return Err(invalid(format!("Получено parts={parts}. Допустимо от 1 до 16."))); }
    if gap > 15 { return Err(invalid(format!("Получено gap_ms={gap}. Допустимо от 0 до 15 мс."))); }
    if parts == 1 && gap != 0 { return Err(invalid("При parts=1 поле gap_ms должно равняться нулю.")); }
    let code = input.reason.as_str().ok_or_else(|| invalid("Поле reason должно содержать код цели."))?;
    let goal = match code {
        "baseline" => "получить контрольный замер",
        "latency" => "снизить задержку",
        "timeouts" => "проверить влияние на таймауты",
        "retries" => "проверить повторные передачи",
        "compare" => "сравнить с предыдущей попыткой",
        "stable" => "проверить стабильность результата",
        _ => return Err(invalid("Неизвестный код цели в поле reason.")),
    };
    Ok(Decision {
        plan: Plan { parts: parts as u8, gap_ms: gap as u8 },
        reason: code.into(),
        goal,
        explanation: input.explanation.as_deref().and_then(|s| public_summary(s, secret)),
    })
}

pub(crate) fn message_text(body: &[u8]) -> Result<String, Failure> {
    let root: Value = serde_json::from_slice(body).map_err(|_| invalid("NVIDIA вернула повреждённый ответ API."))?;
    let choice = root.pointer("/choices/0").ok_or_else(|| invalid("Нет результата в choices[0]."))?;
    match choice["finish_reason"].as_str() {
        Some("length" | "max_tokens") => return Err(invalid("NVIDIA прервала ответ по лимиту токенов. Незавершённый результат отклонён.")),
        Some("content_filter" | "safety") => return Err(String::from("Ответ остановлен фильтром NVIDIA.").into()),
        Some("stop") | None => {}
        _ => return Err(invalid("Модель завершила запрос без обычного ответа.")),
    }
    let message = &choice["message"];
    if !message["refusal"].is_null() && message["refusal"].as_str() != Some("") {
        return Err(String::from("Модель отказалась выполнить запрос.").into());
    }
    if message["tool_calls"].as_array().is_some_and(|arr| !arr.is_empty()) {
        return Err(invalid("Получен вызов инструмента. Ожидался JSON с параметрами."));
    }
    let text = match &message["content"] {
        Value::String(s) => s.clone(),
        Value::Array(values) => values.iter().filter(|v| v["type"] == "text")
            .filter_map(|v| v["text"].as_str()).collect::<String>(),
        _ => String::new(),
    };
    if text.trim().is_empty() { return Err(invalid("NVIDIA не вернула итоговый текст в message.content.")); }
    Ok(text)
}

pub fn parse(body: &[u8], secret: &str) -> Result<Decision, Failure> {
    decode(&message_text(body)?, secret)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn answer(text: &str, finish: &str) -> Vec<u8> {
        serde_json::to_vec(&json!({"choices":[{"finish_reason":finish,
            "message":{"content":text,"reasoning_content":"INTERNAL"}}]})).unwrap()
    }
    #[test]
    fn final_summary_and_parameters_are_separate_from_private_fields() {
        let input = r#"{"parts":3,"gap_ms":4,"reason":"compare","explanation":"Проверю задержку."}"#;
        let d = parse(&answer(input,"stop"), "").unwrap();
        assert_eq!(d.explanation.as_deref(), Some("Проверю задержку."));
        assert_eq!(d.plan.parts, 3);
        assert!(!serde_json::to_string(&d).unwrap().contains("INTERNAL"));
        let array = json!({"choices":[{"message":{"content":[{"type":"reasoning","text":"INTERNAL"},
            {"type":"text","text":input}]}}]});
        assert!(parse(array.to_string().as_bytes(), "").is_ok());
        assert!(parse(&answer(input,"length"), "").unwrap_err().message.contains("токенов"));
        assert!(!parse(&answer(input,"content_filter"), "").unwrap_err().format);
    }
    #[test]
    fn refuses_unsafe_text_and_provides_specific_errors() {
        for s in ["Bearer token", "nvapi-secret", "sensitive_value", "<think>test</think>"] {
            assert!(public_summary(s,"sensitive_value").is_none());
        }
        for (text, hint) in [
            ("", "content"),
            (r#"{"parts":3,"gap_ms":4}"#, "reason"),
            (r#"{"parts":18,"gap_ms":4,"reason":"stable"}"#, "parts=18"),
            (r#"{"parts":3,"parts":3,"gap_ms":4,"reason":"stable"}"#, "повторяющихся"),
            (r#"{"parts":3,"gap_ms":4,"reason":"stable","INTERNAL":"raw"}"#, "непредусмотренные"),
        ] {
            let err = parse(&answer(text,"stop"), "").unwrap_err();
            assert!(err.message.contains(hint), "{}", err.message);
            assert!(!err.message.contains("INTERNAL"));
        }
    }
}
