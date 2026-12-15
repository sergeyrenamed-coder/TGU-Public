//! Optional NVIDIA test controller. No model output is interpreted as code or an address.
use crate::diagnostics::{DiagnosticsSnapshot, NetworkCheck};
use keyring::{Entry, Error as KeyError};
use crate::nvidia_reply::{self, Decision, Failure};
use serde::Serialize;
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    sync::Mutex,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::sync::oneshot;

#[path = "rnmd_trials.rs"]
mod trials;
use trials::{Lab, Score};

const MAX_CALLS: u8 = 5;
const PERIOD: Duration = Duration::from_secs(30);
const STORE_ERROR: &str = "Не удалось открыть хранилище учётных данных Windows.";
const NO_KEY: &str = "Сначала сохрани API-ключ NVIDIA в TGU.";
const PROMPT: &str = r#"Return a single JSON object for a paired connection quality test, no markdown.
Fields: parts (integer 1..16), gap_ms (integer 0..15), reason ("baseline", "latency", "timeouts", "retries", "compare", "stable"), explanation (a short user-facing sentence in Russian, under 240 characters). No additional fields.
Summarize one observed fact and the purpose of the test. Exclude private reasoning, instructions, links, secrets and invented measurements. Never claim access is restored.
The input contains paired HTTPS measurements. parts is the requested number of writes of the first unchanged TLS record. gap_ms is a delay between writes. For one write use gap_ms=0. The monitor already collected a stable baseline. Prefer more HTTP 2xx, then more completed TLS. HTTP errors are not service success.
Use only the supplied observations. Propose a single untested, supported configuration for a controlled monitor comparison and state a testable hypothesis. Never infer effects of untested changes. The numeric history contains independently measured outcomes, newest first. Prior results may be from earlier sessions. Avoid plans in tested_this_series and inconclusive_this_series. Inconclusive means unscored, never a loss. If no useful comparison is possible, keep current_plan. This is a hold and is not scored. Two consecutive holds end the experiment."#;
const TEST_PROMPT: &str = r#"This is an API format check. Return only this JSON object: {"parts":1,"gap_ms":0,"reason":"baseline","explanation":"Проверка API без сетевых замеров. Параметры подключения не меняются."}"#;

fn entry() -> Result<Entry, String> {
    Entry::new("com.rnmdteam.tgu.desktop.nvidia", "api-key-v1").map_err(|_| STORE_ERROR.into())
}

pub(crate) fn key() -> Result<String, String> {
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

pub(crate) fn validate_model(model: &str) -> Result<(), String> {
    let valid = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b));
    if model.len() > 120 || !model.split_once('/').is_some_and(|(a,b)| valid(a) && valid(b)) {
        return Err("Укажи идентификатор модели в формате автор/модель.".into());
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, serde::Deserialize)]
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

// Only this allowlist of numeric fields can enter the external request.
#[derive(Clone, Default, Serialize)]
struct Totals {
    checks: usize, tcp_ok: usize, tls_ok: usize, http_2xx: usize, tls_timeouts: usize,
    retransmitting: usize, tcp_samples: usize, median_tcp_ms: Option<u64>,
    records_written: usize, writes: u64, connect_failures: usize,
}
fn totals<'a>(checks: impl Iterator<Item = &'a NetworkCheck>) -> Totals {
    let mut t = Totals::default();
    let mut times = Vec::new();
    for c in checks {
        t.checks += 1;
        t.connect_failures += usize::from(c.failed_stage.as_deref() == Some("connect"));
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

fn completion(model: &str, prompt: &str, input: Value) -> Value {
    let mut body = json!({
        "model": model, "temperature": 0.1, "max_tokens": 512, "stream": false,
        "messages": [
            {"role": "system", "content": prompt},
            {"role": "user", "content": input.to_string()}
        ]
    });
    nvidia_reply::configure(&mut body, model);
    body
}

fn test_body(model: &str) -> Value {
    completion(model, TEST_PROMPT, json!({"mode":"api_check"}))
}

#[cfg(test)]
fn request_body(model: &str, data: &[Observation], repair: bool) -> Value {
    experiment_body(model, data, repair, &Lab::default())
}

fn experiment_body(model: &str, data: &[Observation], repair: bool, lab: &Lab) -> Value {
    let mut body = completion(model, PROMPT, json!({
        "mode": "measurement", "cycle_count": data.len(),
        "current_plan": data.last().map(|o| o.plan), "observations": data,
        "evaluations": lab.memory, "tested_this_series": lab.seen, "consecutive_holds": lab.holds,
        "inconclusive_this_series": lab.unscored
    }));
    if repair {
        body["messages"][0]["content"] = json!(format!("{PROMPT}\nThe last answer failed validation. Return only the four JSON fields with a one-sentence public summary. Recheck integer ranges and use zero gap for one write."));
    }
    body
}

// Keep the summary with its request even when more cycles finish before the reply.
fn batch_summary(index: u8, end: u64, data: &[Observation]) -> String {
    let start = end + 1 - data.len() as u64;
    let range = if start == end { format!("цикл {end}") } else { format!("циклы {start}–{end}") };
    let sum = |metric: fn(&Observation) -> usize| data.iter().map(metric).sum::<usize>();
    format!("Запрос №{index} · {range} · TLS напрямую {}/{} · RNMD {}/{} · HTTP 2xx через RNMD {}/{}",
        sum(|o| o.direct.tls_ok), sum(|o| o.direct.checks), sum(|o| o.proxy.tls_ok),
        sum(|o| o.proxy.checks), sum(|o| o.proxy.http_2xx), sum(|o| o.proxy.checks))
}

async fn ask(model: &str, body: Value) -> Result<Decision, Failure> {
    validate_model(model)?;
    let secret = key()?;
    let bytes = crate::nvidia_http::post(secret.clone(), body).await?;
    nvidia_reply::parse(&bytes, &secret)
}

#[tauri::command]
pub async fn nvidia_test(model: String) -> Result<String, String> {
    let decision = ask(&model, test_body(&model)).await.map_err(|e| e.message)?;
    let note = decision.explanation.unwrap_or_default();
    Ok(format!("API ответил. Формат проверен · {}. Настройки не изменены. {note}", decision.plan.label()))
}

#[tauri::command]
pub async fn nvidia_retry(app: tauri::AppHandle, session: u64) -> Result<(), String> {
    use tauri::Manager;
    let direct = app.state::<crate::dpi_lab::LabState>().rnmd_status().await;
    if !direct.active || direct.session != session { return Err("Сеанс уже завершён.".into()); }
    let controller = direct.controller.ok_or("Выбери режим NVIDIA.")?;
    controller.state().resume()?;
    Ok(())
}

#[derive(Clone, Serialize)]
pub struct Event { at_ms: u64, kind: &'static str, text: String }

#[derive(Clone, Serialize)]
pub struct View {
    model: String, plan: Plan, calls: u8, limit: u8, waiting: bool,
    events: VecDeque<Event>,
    lab: Lab,
    decisions: u8, changes: u8,
    last_batch: Option<String>,
    last_answer: Option<Decision>,
    problem: Option<String>,
    suspended: bool,
    retry_queued: bool,
    can_retry: bool,
}

struct Pending {
    batch: String,
    task: tokio::task::JoinHandle<()>,
    rx: oneshot::Receiver<Result<Decision, Failure>>,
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

    fn apply(&mut self, result: Result<Decision, Failure>) {
        let batch = self.pending.as_ref().map(|pending| pending.batch.clone());
        self.cancel();
        if self.closed || self.view.suspended { return; }
        let was_retry = self.view.retry_queued;
        self.view.retry_queued = false;
        self.view.can_retry = false;
        match result {
            Ok(mut answer) => {
                self.view.problem = None;
                self.view.last_batch = batch;
                self.view.decisions += 1;
                // A stale format-check sentence is not an explanation of measured data.
                if answer.explanation.as_deref().is_some_and(|s| s.to_lowercase().contains("без сетевых замеров")) {
                    answer.explanation = None;
                    self.log("summary", "Пояснение противоречит отправленным замерам и скрыто.".into());
                }
                self.log("model", format!("NVIDIA · {}. Цель — {}.", answer.plan.label(), answer.goal));
                if let Some(summary) = &answer.explanation {
                    self.log("summary", summary.clone());
                }
                if self.view.lab.proposal(answer.plan) {
                    self.view.changes += 1;
                    self.view.plan = answer.plan;
                }
                self.view.last_answer = Some(answer);
                self.log("action", self.view.lab.note.clone());
            }
            Err(error) => {
                self.view.plan = Plan::BASE;
                self.view.lab.skipped += 1;
                self.view.lab.note = "Ответ отклонён. Без оценки.".into();
                self.view.last_answer = None;
                self.view.last_batch = None;
                self.view.problem = Some(error.message.clone());
                self.log("error", format!("{} Контрольная отправка.", error.message));
                if error.format && !was_retry && self.view.calls < MAX_CALLS {
                    self.view.retry_queued = true;
                    self.log("retry", "Запрошу исправленный JSON в следующий доступный интервал. Повтор входит в лимит.".into());
                } else {
                    self.view.suspended = true;
                    self.view.can_retry = error.format && self.view.calls < MAX_CALLS;
                    self.log("pause", if self.view.calls >= MAX_CALLS {
                        "Лимит запросов исчерпан.".into()
                    } else if self.view.can_retry {
                        "Автоповтор не помог. Доступен ручной повтор.".into()
                    } else { "Автозапросы остановлены до перезапуска RNMD.".into() });
                }
            }
        }
    }

    fn interrupt(&mut self, reason: &str) {
        self.cancel();
        if self.view.plan != Plan::BASE {
            self.view.lab.abort(reason);
            self.view.plan = Plan::BASE;
            self.log("result", self.view.lab.note.clone());
        } else {
            self.view.lab.reset_window();
        }
    }

    fn evaluate(&mut self, snapshot: &DiagnosticsSnapshot) -> Option<Score> {
        let plan = self.view.plan;
        self.observe(Observation::new(snapshot, plan));
        if plan == Plan::BASE && (self.view.lab.holds >= 2 || self.view.suspended || self.concluded) {
            return None;
        }
        let (done, score) = self.view.lab.observe(plan, snapshot);
        if done { self.view.plan = Plan::BASE; }
        if plan != Plan::BASE || self.view.lab.baseline == 0 {
            self.log("result", self.view.lab.note.clone());
        }
        score
    }

    fn resume(&mut self) -> Result<(), String> {
        if self.closed || self.monitor_id.is_none() || !self.view.suspended || !self.view.can_retry
            || self.pending.is_some() || self.view.calls >= MAX_CALLS {
            return Err("Повтор сейчас недоступен. Проверь состояние монитора и лимит.".into());
        }
        self.view.suspended = false;
        self.view.can_retry = false;
        self.view.retry_queued = true;
        self.log("retry", "Ручной повтор запланирован на ближайший доступный цикл.".into());
        Ok(())
    }

    fn due(&self) -> bool {
        !self.closed && !self.view.suspended && self.pending.is_none() && self.view.calls < MAX_CALLS
            && self.view.lab.holds < 2 && self.view.plan == Plan::BASE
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
        if self.history.len() >= 24 { self.history.pop_front(); }
        self.history.push_back(item);
        if self.view.calls >= MAX_CALLS && self.view.plan == Plan::BASE && self.pending.is_none() && !self.concluded && !self.view.suspended {
            self.concluded = true;
            self.log("limit", format!("Лимит запросов исчерпан. Решений {} · изменений настроек {}. Монитор продолжает проверку.",
                self.view.decisions, self.view.changes));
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
            view: View { model, plan: Plan::BASE, calls: 0, limit: MAX_CALLS, waiting: false, events: VecDeque::new(),
                lab: Lab::default(), decisions: 0, changes: 0, last_batch: None,
                last_answer: None, problem: None, suspended: false, retry_queued: false, can_retry: false },
            pending: None, last_request: None, history: VecDeque::new(), closed: false,
            monitor_id: None, cycles: 0, concluded: false,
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
            s.interrupt("монитор остановлен");
            s.monitor_id = None;
            s.log("pause", "Монитор остановлен. Новых запросов к NVIDIA нет.".into());
        }
    }

    pub fn close(&self) {
        let mut s = self.state();
        if !s.closed {
            s.closed = true;
            s.interrupt("сеанс завершён");
            s.log("stop", "Сеанс RNMD завершён.".into());
        }
    }

    // Only switch between measurement batches. No network request or await
    // occurs while holding the controller lock or in the proxy data path.
    pub fn begin(&self, generation: u64) -> Plan {
        let mut s = self.state();
        if s.closed { return Plan::BASE; }
        if s.monitor_id != Some(generation) {
            s.interrupt("смена серии");
            s.view.lab.seen.clear();
            s.view.lab.unscored.clear();
            s.view.lab.holds = 0;
            s.monitor_id = Some(generation);
            s.history.clear();
            s.view.last_answer = None;
            s.view.last_batch = None;
            s.view.plan = Plan::BASE;
            s.log("probe", "Новая серия замеров · без пауз.".into());
        }
        if let Some(pending) = &mut s.pending {
            match pending.rx.try_recv() {
                Ok(decision) => s.apply(decision),
                Err(oneshot::error::TryRecvError::Empty) => (),
                Err(oneshot::error::TryRecvError::Closed) => s.apply(Err(String::from("Запрос прерван.").into())),
            }
        }
        s.view.plan
    }

    pub async fn begin_monitor(&self, generation: u64, path: &std::path::Path, network: &'static str) -> Plan {
        let starting = self.state().monitor_id != Some(generation);
        if starting {
            let file = path.with_file_name("rnmd-experiments.sqlite3");
            let previous = tokio::task::spawn_blocking(move || trials::memory(&file, network, None)).await;
            let mut s = self.state();
            if s.closed { return Plan::BASE; }
            s.view.lab.memory.clear();
            s.view.lab.storage_ok = false;
            if let Ok(Ok(scores)) = previous {
                let count = scores.len();
                s.view.lab.storage_ok = true;
                s.view.lab.memory = scores;
                s.log("memory", format!("SQLite · загружено оценок для этой метки сети {count}."));
            } else {
                s.log("error", "Память SQLite недоступна. Результаты останутся в сеансе.".into());
            }
        }
        self.begin(generation)
    }

    pub fn failed_cycle(&self, generation: u64) {
        let mut s = self.state();
        if !s.closed && s.monitor_id == Some(generation) {
            s.interrupt("ошибка монитора или записи журнала");
            s.log("error", "Замер прерван. Без оценки.".into());
        }
    }

    pub async fn finish_monitor(&self, generation: u64, snapshot: &DiagnosticsSnapshot,
        path: &std::path::Path, network: &'static str) {
        if let Some(score) = self.finish(generation, snapshot) {
            let file = path.with_file_name("rnmd-experiments.sqlite3");
            let saved = tokio::task::spawn_blocking(move || trials::memory(&file, network, Some(score))).await;
            let mut s = self.state();
            if s.monitor_id == Some(generation) {
                s.view.lab.storage_ok = matches!(saved, Ok(Ok(_)));
                if !s.view.lab.storage_ok {
                    s.log("error", "Не удалось записать оценку в SQLite. Она доступна в этом сеансе.".into());
                }
            }
        }
    }

    fn finish(&self, generation: u64, snapshot: &DiagnosticsSnapshot) -> Option<Score> {
        let mut s = self.state();
        if s.closed || s.monitor_id != Some(generation) { return None; }
        let score = s.evaluate(snapshot);
        if !s.due() || s.view.lab.baseline < 2 { return score; }
        let model = s.view.model.clone();
        let data: Vec<_> = s.history.iter().cloned().collect();
        let (tx, rx) = oneshot::channel();
        s.view.calls += 1;
        s.view.waiting = true;
        s.last_request = Some(Instant::now());
        let index = s.view.calls;
        let batch = batch_summary(index, s.cycles, &data);
        s.log("request", batch.clone());
        let repair = s.view.retry_queued;
        let body = experiment_body(&model, &data, repair, &s.view.lab);
        let task = tokio::spawn(async move {
            let _ = tx.send(ask(&model, body).await);
        });
        s.pending = Some(Pending { batch, task, rx });
        score
    }
}

#[cfg(test)]
impl Controller {
    pub(crate) fn fixture() -> Self {
        let c = Self::init("vendor/model".into());
        c.state().view.plan = Plan { parts: 3, gap_ms: 1 };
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
            assert!(nvidia_reply::parse(&wrap(input), "").is_err());
        }
        let Decision { plan, reason, .. } = nvidia_reply::parse(&wrap(r#"{"parts":7,"gap_ms":2,"reason":"compare"}"#), "").unwrap();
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
        let body = request_body("test/model", &[item], false).to_string();
        for token in ["sensitive.example","192.0.2.1","PRIVATE","Bearer"] { assert!(!body.contains(token)); }
    }

    fn sample() -> Observation {
        let totals = Totals { checks: 9, tls_ok: 1, tls_timeouts: 8, ..Default::default() };
        Observation { plan: Plan::BASE, direct: totals.clone(), proxy: totals }
    }

    #[test]
    fn format_check_never_enters_live_or_repair_requests() {
        let model = nvidia_reply::NEMOTRON;
        let check = test_body(model);
        assert!(check.to_string().contains("без сетевых замеров"));
        assert!(!check.to_string().contains("observations"));
        for n in [1, 5, 8, 12, 16] {
            let data = vec![sample(); n];
            for repair in [false, true] {
                let body = request_body(model, &data, repair);
                assert!(!body.to_string().contains("без сетевых замеров"));
                assert!(!body.to_string().contains("api_check"));
                let input: Value = serde_json::from_str(body["messages"][1]["content"].as_str().unwrap()).unwrap();
                assert_eq!(input["mode"], "measurement");
                assert_eq!(input["cycle_count"], n);
                assert_eq!(input["observations"].as_array().unwrap().len(), n);
                assert_eq!(input["current_plan"], json!(Plan::BASE));
            }
        }
        let summary = batch_summary(2, 5, &vec![sample(); 5]);
        assert!(summary.contains("циклы 1–5") && summary.contains("RNMD 5/45"));
        assert!(batch_summary(5, 29, &vec![sample(); 24]).contains("циклы 6–29"));
    }

    #[test]
    fn repeated_baseline_is_one_configuration_and_five_decisions() {
        let c = Controller::init(nvidia_reply::NEMOTRON.into());
        c.begin(1);
        let mut s = c.state();
        for n in 1..=MAX_CALLS {
            s.view.calls = n;
            s.apply(nvidia_reply::parse(&wrap(r#"{"parts":1,"gap_ms":0,"reason":"baseline","explanation":"Проверка API без сетевых замеров. Параметры подключения не меняются."}"#), ""));
        }
        s.observe(sample());
        assert_eq!((s.view.decisions, s.view.changes), (5, 0));
        assert_eq!(s.view.plan, Plan::BASE);
        assert!(s.view.last_answer.as_ref().unwrap().explanation.is_none());
        assert!(!serde_json::to_string(&s.view).unwrap().contains("без сетевых замеров"));
        assert!(s.view.events.back().unwrap().text.contains("изменений настроек 0"));
        assert!(!s.due());
    }

    #[test]
    fn nemotron_uses_schema_without_changing_other_backends() {
        let body = request_body(nvidia_reply::NEMOTRON, &[sample()], false);
        assert_eq!(body["response_format"]["type"], "json_schema");
        assert_eq!(body["chat_template_kwargs"]["enable_thinking"], false);
        assert_eq!(body["response_format"]["json_schema"]["schema"]["additionalProperties"], false);
        assert!(body["messages"][0]["content"].as_str().unwrap().contains("explanation"));
        let fallback = request_body("other/model", &[sample()], true);
        assert!(fallback.get("response_format").is_none());
        assert!(fallback.get("chat_template_kwargs").is_none());
    }

    #[test]
    fn format_repair_is_bounded_and_manual_retry_requires_active_monitor() {
        let c = Controller::fixture();
        c.begin(1);
        let mut s = c.state();
        let bad = || nvidia_reply::parse(&wrap("{}"), "");
        s.view.calls = 1;
        s.apply(bad());
        assert!(s.view.retry_queued && !s.view.suspended);
        assert!(s.resume().is_err());
        s.view.calls += 1;
        s.apply(bad());
        assert!(s.view.can_retry && s.view.suspended && !s.due());
        s.resume().unwrap();
        assert!(s.due());
        assert!(s.resume().is_err());
        s.apply(nvidia_reply::parse(&wrap(r#"{"parts":2,"gap_ms":1,"reason":"compare","explanation":"Проверка задержки."}"#), ""));
        assert!(s.view.problem.is_none() && !s.view.retry_queued);
        assert!(s.view.last_answer.as_ref().unwrap().explanation.is_some());
        assert!(!serde_json::to_string(&s.view).unwrap().contains("private"));
        s.view.calls = MAX_CALLS;
        s.apply(bad());
        assert!(!s.due() && s.resume().is_err() && s.view.last_answer.is_none());
    }

    #[test]
    fn quota_throttle_and_error_stop_requests() {
        let controller = Controller::fixture();
        let mut s = controller.state();
        s.view.plan = Plan::BASE;
        assert!(s.due());
        s.last_request = Some(Instant::now());
        assert!(!s.due());
        s.last_request = None;
        s.view.calls = MAX_CALLS;
        assert!(!s.due());
        s.view.calls = 1;
        s.apply(Err(String::from("HTTP 451").into()));
        assert!(!s.view.can_retry && !s.view.retry_queued);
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
            c.state().pending = Some(Pending { batch: "cycle-1".into(), task, rx });
            tx.send(Ok(Decision { plan: next, goal: "test", reason: "compare".into(), explanation: None })).unwrap();
        };
        assert_eq!(c.begin(10), Plan::BASE);
        c.state().view.lab.baseline = 2;
        queue();
        assert_eq!(c.plan(), Plan::BASE);
        assert_eq!(c.begin(10), next);
        assert_eq!(c.view().last_batch.as_deref(), Some("cycle-1"));
        assert_eq!(c.view().changes, 1);
        queue();
        c.pause();
        assert_eq!(c.begin(11), Plan::BASE);
        assert!(c.view().last_batch.is_none());
        queue();
        c.close();
        assert_eq!(c.begin(11), Plan::BASE);
        assert!(!c.state().due());
    }
}
