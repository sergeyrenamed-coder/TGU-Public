//! Optional NVIDIA test controller. No model output is interpreted as code or an address.
use crate::diagnostics::{DiagnosticsSnapshot, NetworkCheck};
use keyring::{Entry, Error as KeyError};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    sync::Mutex,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::sync::oneshot;

const ENDPOINT: &str = "https://integrate.api.nvidia.com/v1/chat/completions";
const MAX_CALLS: u8 = 5;
const PERIOD: Duration = Duration::from_secs(30);
const STORE_ERROR: &str = "Не удалось открыть хранилище учётных данных Windows.";
const BAD_REPLY: &str = "Ответ модели не прошёл проверку формата и диапазонов.";
const NO_KEY: &str = "Сначала сохрани API-ключ NVIDIA в TGU.";
const PROMPT: &str = r#"You are a connection quality controller for a local desktop test.
Return exactly one JSON object with fields parts (integer 1..16), gap_ms (integer 0..15), reason (one of "baseline", "latency", "timeouts", "retries", "compare", "stable"). No other text.
Each observation describes a batch of paired HTTPS probes. 'parts' is the requested number of writes of the first unchanged TLS record. 'gap_ms' is a delay between writes. For one write use gap_ms=0. Prioritize completed TLS, then HTTP 2xx, then lower latency and less overhead. HTTP errors are not service success. Use prior observed results to select a bounded next experiment. Do not claim a result. If no data is supplied return {"parts":1,"gap_ms":0,"reason":"baseline"}."#;

fn entry() -> Result<Entry, String> {
    Entry::new("com.rnmdteam.tgu.desktop.nvidia", "api-key-v1").map_err(|_| STORE_ERROR.into())
}

fn key() -> Result<String, String> {
    entry()?.get_password().map_err(|e| match e {
        KeyError::NoEntry => NO_KEY.into(),
        _ => STORE_ERROR.into(),
    })
}

#[tauri::command]
pub fn nvidia_key_present() -> Result<bool, String> {
    match entry()?.get_password() {
        Ok(k) => Ok(!k.is_empty()),
        Err(KeyError::NoEntry) => Ok(false),
        Err(_) => Err(STORE_ERROR.into()),
    }
}

#[tauri::command]
pub fn nvidia_save_key(secret: String) -> Result<(), String> {
    let value = secret.trim();
    if !(16..=1024).contains(&value.len()) || !value.bytes().all(|c| c.is_ascii_graphic()) {
        return Err("Вставь сам API-ключ без кавычек, пробелов и префикса Bearer.".into());
    }
    entry()?.set_password(value).map_err(|_| "Windows не удалось сохранить ключ NVIDIA.".to_string())
}

#[tauri::command]
pub fn nvidia_delete_key() -> Result<(), String> {
    match entry()?.delete_credential() {
        Ok(()) | Err(KeyError::NoEntry) => Ok(()),
        Err(_) => Err("Не удалось удалить ключ NVIDIA.".into()),
    }
}

fn validate_model(model: &str) -> Result<(), String> {
    let valid = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b));
    if model.len() > 120 || !model.split_once('/').is_some_and(|(a,b)| valid(a) && valid(b)) {
        return Err("Укажи идентификатор модели в формате автор/модель.".into());
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
pub struct Plan {
    pub parts: u8,
    pub gap_ms: u8,
}
impl Plan {
    const BASE: Self = Self { parts: 1, gap_ms: 0 };
    pub fn chunk_size(self, size: usize) -> usize {
        size.div_ceil(self.parts as usize).max(1)
    }
    pub fn label(self) -> String {
        format!("записей до {} · пауза {} мс", self.parts, self.gap_ms)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reply { parts: u8, gap_ms: u8, reason: String }

type Decision = (Plan, &'static str);
fn parse_response(body: &[u8]) -> Result<Decision, String> {
    let root: Value = serde_json::from_slice(body).map_err(|_| BAD_REPLY)?;
    let content = root.pointer("/choices/0/message/content").and_then(Value::as_str).ok_or(BAD_REPLY)?.trim();
    let content = content.strip_prefix("```json").and_then(|s| s.strip_suffix("```")).unwrap_or(content);
    let r: Reply = serde_json::from_str(content).map_err(|_| BAD_REPLY)?;
    if !(1..=16).contains(&r.parts) || r.gap_ms > 15 || (r.parts == 1 && r.gap_ms != 0) {
        return Err(BAD_REPLY.into());
    }
    let reason = match r.reason.as_str() {
        "baseline" => "получить контрольный замер",
        "latency" => "снизить задержку",
        "timeouts" => "проверить влияние на таймауты",
        "retries" => "проверить повторные передачи",
        "compare" => "сравнить с предыдущей попыткой",
        "stable" => "проверить стабильность результата",
        _ => return Err(BAD_REPLY.into()),
    };
    Ok((Plan { parts: r.parts, gap_ms: r.gap_ms }, reason))
}

// Only this allowlist of numeric fields can enter the external request.
#[derive(Clone, Default, Serialize)]
struct Totals {
    checks: usize, tcp_ok: usize, tls_ok: usize, http_2xx: usize, tls_timeouts: usize,
    retransmitting: usize, tcp_samples: usize, median_tcp_ms: Option<u64>,
    records_written: usize, writes: u64,
}
fn totals<'a>(checks: impl Iterator<Item = &'a NetworkCheck>) -> Totals {
    let mut t = Totals::default();
    let mut times = Vec::new();
    for c in checks {
        t.checks += 1;
        t.tcp_ok += usize::from(c.tcp_443);
        if c.tcp_443 {
            if let Some(ms) = c.tcp_ms { times.push(ms); }
        }
        t.tls_ok += usize::from(c.tls_version.is_some());
        t.http_2xx += usize::from(matches!(c.http_status, Some(200..=299)));
        t.tls_timeouts += usize::from(c.failed_stage.as_deref() == Some("tls") && c.outcome == "timeout");
        if let Some(s) = &c.tcp_info.latest {
            t.tcp_samples += 1;
            t.retransmitting += usize::from(s.retrans_bytes > 0);
        }
        if let Some(p) = &c.proxy {
            t.records_written += usize::from(p.paced_writes > 0);
            t.writes += p.paced_writes;
        }
    }
    times.sort_unstable();
    let n = times.len();
    if n > 0 { t.median_tcp_ms = Some((times[(n-1)/2] + times[n/2]) / 2); }
    t
}

#[derive(Clone, Serialize)]
struct Observation { plan: Plan, direct: Totals, proxy: Totals }
impl Observation {
    fn new(snapshot: &DiagnosticsSnapshot, plan: Plan) -> Self {
        Self {
            plan,
            direct: totals(snapshot.network_checks.iter().filter(|c| snapshot.rnmd_checks.iter().any(|r| r.host == c.host))),
            proxy: totals(snapshot.rnmd_checks.iter()),
        }
    }
}

fn request_body(model: &str, data: &[Observation]) -> Value {
    json!({
        "model": model, "temperature": 0.1, "max_tokens": 160, "stream": false,
        "messages": [
            {"role": "system", "content": PROMPT},
            {"role": "user", "content": json!({"observations":data}).to_string()}
        ]
    })
}

async fn ask(model: &str, observations: &[Observation]) -> Result<Decision, String> {
    validate_model(model)?;
    let client = reqwest::Client::builder().https_only(true).no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(6)).timeout(Duration::from_secs(20))
        .build().map_err(|_| "Не удалось создать клиент NVIDIA.")?;
    let mut response = client.post(ENDPOINT).bearer_auth(key()?)
        .json(&request_body(model, observations)).send().await.map_err(|e| {
            if e.is_timeout() { "Нет ответа NVIDIA за 20 секунд." } else { "Ошибка подключения к NVIDIA." }
        })?;
    match response.status().as_u16() {
        200 => {}
        401 | 403 => return Err("NVIDIA отклонила ключ или доступ к модели.".into()),
        400 | 404 | 422 => return Err("Проверь идентификатор и совместимость модели в NVIDIA.".into()),
        429 => return Err("NVIDIA сообщила об ограничении запросов или квоты.".into()),
        code => return Err(format!("Ошибка NVIDIA HTTP {code}.")),
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| "Не удалось прочитать ответ NVIDIA.")? {
        if bytes.len() + chunk.len() > 65536 { return Err(BAD_REPLY.into()); }
        bytes.extend_from_slice(&chunk);
    }
    parse_response(&bytes)
}

#[tauri::command]
pub async fn nvidia_test(model: String) -> Result<String, String> {
    let (plan, _) = ask(&model, &[]).await?;
    Ok(format!("API ответил. Формат проверен · {}. Настройки не изменены.", plan.label()))
}

#[derive(Clone, Serialize)]
pub struct Event { at_ms: u64, kind: &'static str, text: String }

#[derive(Clone, Serialize)]
pub struct View {
    model: String, plan: Plan, calls: u8, limit: u8, waiting: bool,
    events: VecDeque<Event>,
}

struct Pending {
    task: tokio::task::JoinHandle<()>,
    rx: oneshot::Receiver<Result<Decision, String>>,
}
impl Drop for Pending {
    fn drop(&mut self) { self.task.abort(); }
}

struct State {
    view: View,
    pending: Option<Pending>,
    last_request: Option<Instant>,
    history: VecDeque<Observation>,
    closed: bool,
    suspended: bool,
    monitor_id: Option<u64>,
    cycles: u64,
    concluded: bool,
}

impl State {
    fn log(&mut self, kind: &'static str, text: String) {
        let at_ms = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64;
        if self.view.events.len() >= 80 { self.view.events.pop_front(); }
        self.view.events.push_back(Event { at_ms, kind, text });
    }

    fn cancel(&mut self) {
        self.pending = None;
        self.view.waiting = false;
    }

    fn apply(&mut self, result: Result<Decision, String>) {
        self.cancel();
        if self.closed || self.suspended { return; }
        match result {
            Ok((plan, reason)) => {
                self.log("model", format!("NVIDIA · {}. Цель — {reason}.", plan.label()));
                let changed = self.view.plan != plan;
                self.view.plan = plan;
                self.log("action", if changed { "Применено к новым подключениям.".into() }
                    else { "Оставлены текущие параметры.".into() });
            }
            Err(error) => {
                self.view.plan = Plan::BASE;
                self.suspended = true;
                self.log("error", format!("{error} Контрольный режим. Запросы остановлены до перезапуска RNMD."));
            }
        }
    }

    fn due(&self) -> bool {
        !self.closed && !self.suspended && self.pending.is_none() && self.view.calls < MAX_CALLS
            && self.last_request.is_none_or(|t| t.elapsed() >= PERIOD)
    }

    fn observe(&mut self, item: Observation) {
        self.cycles += 1;
        let n = self.cycles;
        let p = &item.proxy;
        let d = &item.direct;
        self.log("probe", format!(
            "Цикл {n} · TLS напрямую {}/{} · RNMD {}/{} · HTTP 2xx через RNMD {}/{} · таймаутов TLS {} · повторов на {} из {} соединений.",
            d.tls_ok, d.checks, p.tls_ok, p.checks, p.http_2xx, p.checks, p.tls_timeouts, p.retransmitting, p.tcp_samples));
        self.log("wire", format!("{} · фактически {} записей для {} подключений.", item.plan.label(), p.writes, p.records_written));
        if let Some(old) = self.history.back().filter(|old| old.plan != item.plan) {
            self.log("result", format!("После изменения · TLS {}/{} → {}/{} · HTTP 2xx {} → {}.",
                old.proxy.tls_ok, old.proxy.checks, p.tls_ok, p.checks, old.proxy.http_2xx, p.http_2xx));
        }
        if self.history.len() >= 24 { self.history.pop_front(); }
        self.history.push_back(item);
        if self.view.calls >= MAX_CALLS && self.pending.is_none() && !self.concluded && !self.suspended {
            self.concluded = true;
            self.log("limit", "Лимит теста исчерпан. Последние параметры сохранены до остановки RNMD. Монитор продолжает проверку.".into());
        }
    }
}

pub struct Controller(Mutex<State>);

impl Controller {
    pub fn new(model: String) -> Result<Self, String> {
        validate_model(&model)?;
        if !nvidia_key_present()? { return Err(NO_KEY.into()); }
        Ok(Self::init(model))
    }

    fn init(model: String) -> Self {
        let mut state = State {
            view: View { model, plan: Plan::BASE, calls: 0, limit: MAX_CALLS, waiting: false, events: VecDeque::new() },
            pending: None, last_request: None, history: VecDeque::new(), closed: false,
            suspended: false, monitor_id: None, cycles: 0, concluded: false,
        };
        state.log("start", "Контрольный замер · одна запись без пауз. Ожидаю результаты монитора.".into());
        Self(Mutex::new(state))
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn view(&self) -> View { self.state().view.clone() }
    pub fn plan(&self) -> Plan { self.state().view.plan }

    pub fn pause(&self) {
        let mut s = self.state();
        if !s.closed {
            s.cancel();
            s.monitor_id = None;
            s.log("pause", "Монитор остановлен. Новых запросов к NVIDIA нет.".into());
        }
    }

    pub fn close(&self) {
        let mut s = self.state();
        if !s.closed {
            s.closed = true;
            s.cancel();
            s.log("stop", "Сеанс RNMD завершён.".into());
        }
    }

    // Only switch between measurement batches. No network request or await
    // occurs while holding the controller lock or in the proxy data path.
    pub fn begin(&self, generation: u64) -> Plan {
        let mut s = self.state();
        if s.closed { return Plan::BASE; }
        if s.monitor_id != Some(generation) {
            s.cancel();
            s.monitor_id = Some(generation);
            s.history.clear();
            s.view.plan = Plan::BASE;
            s.log("probe", "Новая серия замеров · без пауз.".into());
        }
        if let Some(pending) = &mut s.pending {
            match pending.rx.try_recv() {
                Ok(decision) => s.apply(decision),
                Err(oneshot::error::TryRecvError::Empty) => (),
                Err(oneshot::error::TryRecvError::Closed) => s.apply(Err("Запрос прерван.".into())),
            }
        }
        s.view.plan
    }

    pub fn finish(&self, generation: u64, snapshot: &DiagnosticsSnapshot) {
        let mut s = self.state();
        if s.closed || s.monitor_id != Some(generation) || snapshot.rnmd_checks.is_empty() { return; }
        let observation = Observation::new(snapshot, s.view.plan);
        s.observe(observation);
        if !s.due() { return; }
        let model = s.view.model.clone();
        let data: Vec<_> = s.history.iter().cloned().collect();
        let (tx, rx) = oneshot::channel();
        s.view.calls += 1;
        s.view.waiting = true;
        s.last_request = Some(Instant::now());
        let index = s.view.calls;
        s.log("request", format!("Запрос NVIDIA {index}/{MAX_CALLS} · агрегированные показатели {} циклов.", data.len()));
        let task = tokio::spawn(async move { let _ = tx.send(ask(&model, &data).await); });
        s.pending = Some(Pending { task, rx });
    }
}

#[cfg(test)]
impl Controller {
    pub(crate) fn fixture() -> Self {
        let c = Self::init("vendor/model".into());
        c.state().apply(Ok((Plan { parts: 3, gap_ms: 1 }, "test")));
        c
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn wrap(content: &str) -> Vec<u8> {
        serde_json::to_vec(&json!({"choices":[{"message":{"content":content,"reasoning_content":"private"}}]})).unwrap()
    }
    #[test]
    fn rejects_bad_actions_extra_fields_and_free_text() {
        for input in [
            r#"{"parts":0,"gap_ms":5,"reason":"compare"}"#,
            r#"{"parts":17,"gap_ms":1,"reason":"latency"}"#,
            r#"{"parts":2,"gap_ms":16,"reason":"compare"}"#,
            r#"{"parts":1,"gap_ms":1,"reason":"compare"}"#,
            r#"{"parts":3,"gap_ms":1,"reason":"compare","command":"foo"}"#,
            r#"{"parts":3,"gap_ms":1,"reason":"private"}"#,
            "private",
        ] {
            assert_eq!(parse_response(&wrap(input)), Err(BAD_REPLY.into()));
        }
        let (plan, reason) = parse_response(&wrap(r#"{"parts":7,"gap_ms":2,"reason":"compare"}"#)).unwrap();
        assert_eq!(plan.parts, 7);
        assert!(!reason.contains("private"));
        assert!(validate_model("https://example.com").is_err());
        assert!(validate_model("meta/llama-3.3-70b-instruct").is_ok());
    }

    #[test]
    fn outgoing_json_has_no_connection_identifiers_or_raw_errors() {
        let check = NetworkCheck {
            host: "sensitive.example".into(), remote_address: Some("192.0.2.1".into()),
            adapter_name: Some("PRIVATE".into()), detail: "PRIVATE".into(), tcp_443: true,
            http_status: Some(404), tls_version: Some("TLS".into()), ..Default::default()
        };
        let snapshot = DiagnosticsSnapshot {
            network_checks: vec![check.clone()], rnmd_checks: vec![check], ..Default::default()
        };
        let item = Observation::new(&snapshot, Plan::BASE);
        assert_eq!(item.proxy.http_2xx, 0);
        assert_eq!(item.direct.tls_ok, 1);
        let body = request_body("test/model", &[item]).to_string();
        for token in ["sensitive.example","192.0.2.1","PRIVATE","Bearer"] { assert!(!body.contains(token)); }
    }

    #[test]
    fn quota_throttle_and_error_stop_requests() {
        let controller = Controller::fixture();
        let mut s = controller.state();
        assert!(s.due());
        s.last_request = Some(Instant::now());
        assert!(!s.due());
        s.last_request = None;
        s.view.calls = MAX_CALLS;
        assert!(!s.due());
        s.view.calls = 1;
        s.apply(Err(BAD_REPLY.into()));
        assert_eq!(s.view.plan, Plan::BASE);
        assert!(!s.due());
        for i in 0..110 { s.log("probe", i.to_string()); }
        assert_eq!(s.view.events.len(), 80);
    }

    #[tokio::test]
    async fn applies_only_between_cycles_and_drops_stale_decisions() {
        let c = Controller::init("test/model".into());
        let next = Plan { parts: 4, gap_ms: 3 };
        let queue = || {
            let (tx, rx) = oneshot::channel();
            let task = tokio::spawn(async {});
            c.state().pending = Some(Pending { task, rx });
            tx.send(Ok((next, "test"))).unwrap();
        };
        assert_eq!(c.begin(10), Plan::BASE);
        queue();
        assert_eq!(c.plan(), Plan::BASE);
        assert_eq!(c.begin(10), next);
        queue();
        c.pause();
        assert_eq!(c.begin(11), Plan::BASE);
        queue();
        c.close();
        assert_eq!(c.begin(11), Plan::BASE);
        assert!(!c.state().due());
    }
}
