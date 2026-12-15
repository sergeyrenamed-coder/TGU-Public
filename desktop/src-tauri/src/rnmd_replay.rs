//! Model-generated programs run on recorded observations only. This module has
//! no API for changing a transport, applying a plan, or originating probes.
#[path = "replay_program.rs"]
mod program;
use program::{Frame, Reading, Stats};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    io::Read,
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};
use tauri::{AppHandle, State};

const LIMIT: usize = 5;
const PERIOD: Duration = Duration::from_secs(30);
const NOT_ENOUGH: &str = "Нужно хотя бы шесть полных парных циклов в последнем сеансе RNMD. Запусти контрольный режим и дождись замеров.";
const TASK: &str = r#"Write a new small deterministic Rhai program for an OFFLINE two-link replay.
Output only JSON with one string field code. Use only ASCII, under 900 bytes, no comments.
The same program runs independently for each stream for each tick. Its final expression is an integer 0 for A or 1 for B, without trailing semicolon. Inputs are integers from the PREVIOUS paired sample: a_ms,b_ms (elapsed), a_ok,b_ok (HTTP 2xx flags), a_tls,b_tls (TLS flags), tick (starts at 1), last (previous choice, initial 0), streak (consecutive missed 2xx). Mutable integers m0,m1 persist per stream, start at 0 and must stay within +/-1000000. Only use if/else, braces, let with local names v0 through v7, integer arithmetic, comparisons, assignment, && and ||. No loops, calls, arrays, functions, strings, or other names. Avoid divide by zero. No access to files, network or real traffic.
Maximize HTTP successes, then TLS completions, then minimize time of successful HTTP. Try distinct behavior from previous attempts. Use the best code and feedback below to improve the decision logic. Do not claim real connectivity."#;

fn parse_frame(row: &Value) -> Option<Frame> {
    let a = row["network_checks"].as_array()?;
    let b = row["rnmd_checks"].as_array()?;
    if b.len() != 9 { return None; }
    let mut frame = Frame::default();
    let mut count = 0;
    for &host in crate::diagnostics::NETWORK_HOSTS.iter().filter(|h| crate::dpi_lab::allowed(h)) {
        let find = |items: &Vec<Value>| -> Option<Reading> {
            let item = items.iter().find(|c| c["host"].as_str() == Some(host))?;
            if item["failed_stage"].as_str() == Some("connect") ||
                item["outcome"].as_str() == Some("proxy_error") { return None; }
            let ms = item["elapsed_ms"].as_u64()?;
            if ms > 120_000 || item["outcome"].as_str()?.is_empty() { return None; }
            Some(Reading {
                ms: ms as i64,
                tls: item["tls_version"].as_str().is_some_and(|s| !s.is_empty()),
                ok: matches!(item["http_status"].as_u64(), Some(200..=299)),
            })
        };
        *frame.get_mut(count)? = [find(a)?, find(b)?];
        count += 1;
    }
    (count == 9).then_some(frame)
}

#[derive(Default)]
struct Tape {
    key: Option<(u64, String, String)>,
    latest: u64,
    excluded: usize,
    frames: VecDeque<Frame>,
}

impl Tape {
    // Reproducible, deliberately artificial workload. No network identifiers.
    fn synthetic() -> Self {
        let mut tape = Self::default();
        for tick in 0..36 {
            let frame = std::array::from_fn(|i| {
                std::array::from_fn(|link| {
                    let step = tick + 3*i;
                    let slow = (step / 6) % 2 == link;
                    let tls = !(slow && step % 6 < 3);
                    let ok = tls && (step + link * 7) % 13 != 0;
                    let jitter = ((step * 29 + link * 17) % 56) as i64;
                    let ms = if !tls { 6000 } else if slow { 520 + jitter } else { 110 + jitter };
                    Reading { ms, tls, ok }
                })
            });
            tape.frames.push_back(frame);
        }
        tape
    }

    fn append(&mut self, row: &Value) {
        if row["rnmd_active"].as_bool() != Some(true) { return; }
        let Some(id) = row["rnmd_session"].as_u64() else { return; };
        let Some(time) = row["generated_at_ms"].as_u64() else { return; };
        if time <= self.latest { return; }
        let key = (id, row["network_label"].as_str().unwrap_or_default().into(),
            row["rnmd_mode"].as_str().unwrap_or_default().into());
        if self.key.as_ref() != Some(&key) || time - self.latest > 60_000 {
            self.frames.clear();
            self.excluded = 0;
            self.key = Some(key);
        }
        self.latest = time;
        if let Some(frame) = parse_frame(row) {
            self.frames.push_back(frame);
            if self.frames.len() > 48 { self.frames.pop_front(); }
        } else {
            self.excluded += 1;
        }
    }

    fn load(path: &Path) -> Result<Self, String> {
        let mut tape = Self::default();
        for file in [path.with_extension("jsonl.1"), path.to_owned()] {
            let Ok(source) = std::fs::File::open(file) else { continue; };
            let mut bytes = Vec::new();
            source.take(12 * 1024 * 1024).read_to_end(&mut bytes)
                .map_err(|_| "Не удалось прочитать журнал монитора.".to_string())?;
            for line in bytes.split(|c| *c == b'\n').filter(|s| s.len() <= 512 * 1024) {
                if let Ok(row) = serde_json::from_slice::<Value>(line) { tape.append(&row); }
            }
        }
        if tape.frames.len() < 6 { return Err(NOT_ENOUGH.into()); }
        Ok(tape)
    }
}

#[derive(Serialize, Clone)]
struct Attempt {
    code: Option<String>,
    result: Option<Stats>,
    issue: Option<&'static str>,
}

#[derive(Serialize, Clone, Default)]
pub struct View {
    id: u64,
    running: bool,
    status: String,
    calls: usize,
    synthetic: bool,
    cycles: usize,
    excluded: usize,
    controls: [Stats;2],
    attempts: Vec<Attempt>,
    best: Option<usize>,
    validation: Option<Stats>,
    validation_controls: Option<[Stats;2]>,
}

struct Replay {
    frames: Vec<Frame>,
    split: usize,
    paths: Vec<Vec<u8>>,
    view: View,
}

impl Replay {
    fn new(tape: Tape, id: u64) -> Self {
        let frames: Vec<_> = tape.frames.into();
        let split = frames.len() - frames.len() / 3;
        let view = View {
            id, running: true, cycles: frames.len(), excluded: tape.excluded,
            controls: program::controls(&frames[1..split]),
            ..View::default()
        };
        Self { frames, split, view, paths: vec![] }
    }
    fn distinguishable(&self) -> bool {
        // The held-out suffix must have no effect on the decision to query NVIDIA.
        self.frames[1..self.split].iter().flatten().any(|[a,b]| {
            a.ok != b.ok || a.tls != b.tls || (a.ok && b.ok && a.ms != b.ms)
        })
    }

    fn request(&self, model: &str) -> Value {
        let feedback: Vec<_> = self.view.attempts.iter().map(|a|
            json!({"metrics":a.result,"issue":a.issue})).collect();
        let best = self.view.best.and_then(|i| self.view.attempts[i].code.as_deref());
        let input = json!({"controls":self.view.controls, "feedback":feedback, "best_code":best});
        let mut body = json!({
            "model":model, "temperature":0.45, "max_tokens":900, "stream":false,
            "messages":[{"role":"system","content":TASK},{"role":"user","content":input.to_string()}]
        });
        if model.eq_ignore_ascii_case(crate::nvidia_reply::NEMOTRON) {
            body["chat_template_kwargs"] = json!({"enable_thinking":false});
            body["response_format"] = json!({"type":"json_schema","json_schema":{
                "name":"offline_program","strict":true,
                "schema":{"type":"object","properties":{"code":{"type":"string"}},
                "required":["code"],"additionalProperties":false}
            }});
        }
        body
    }

    fn try_code(&mut self, candidate: Result<String, &'static str>) {
        let mut attempt = Attempt { code: None, result: None, issue: None };
        let outcome = candidate.and_then(|code| {
            if !program::allowed(&code) { return Err("unsupported_syntax"); }
            attempt.code = Some(code.clone());
            let data = program::execute(&code, &self.frames[..self.split], self.split)?;
            if self.paths.contains(&data.choices) { return Err("repeated_choices"); }
            self.paths.push(data.choices);
            Ok(data.train)
        });
        match outcome {
            Err(issue) => attempt.issue = Some(issue),
            Ok(stats) => {
                if self.view.best.and_then(|i| self.view.attempts[i].result)
                    .is_none_or(|old| stats.rank() > old.rank()) {
                    self.view.best = Some(self.view.attempts.len());
                }
                attempt.result = Some(stats);
            }
        }
        self.view.attempts.push(attempt);
    }

    fn finish(&mut self) {
        self.view.running = false;
        self.view.status = "Нет программы с подтверждённым исполнением.".into();
        if let Some(i) = self.view.best {
            if let Some(code) = self.view.attempts[i].code.as_ref() {
                if let Ok(result) = program::execute(code, &self.frames, self.split) {
                    self.view.validation = Some(result.check);
                    self.view.validation_controls = Some(program::controls(&self.frames[self.split..]));
                    self.view.status = "Симуляция завершена. Итог по отложенным циклам.".into();
                } else {
                    self.view.status = "Ошибка исполнения на отложенных циклах. Итог без оценки.".into();
                }
            }
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Generated { code: String }

fn extract(bytes: &[u8], key: &str) -> Result<String, &'static str> {
    let text = crate::nvidia_reply::message_text(bytes).map_err(|_| "invalid_response")?;
    let text = text.trim();
    let text = text.strip_prefix("```json").and_then(|s| s.strip_suffix("```")).unwrap_or(text);
    let Generated {code} = serde_json::from_str(text).map_err(|_| "invalid_response")?;
    if !key.is_empty() && code.contains(key) { return Err("invalid_response"); }
    Ok(code)
}

#[derive(Default)]
struct Job {
    view: View,
    handle: Option<tauri::async_runtime::JoinHandle<()>>,
}

#[derive(Default)]
pub struct ReplayState(Arc<Mutex<Job>>);

#[tauri::command]
pub fn replay_status(state: State<'_, ReplayState>) -> View {
    state.0.lock().unwrap_or_else(|e| e.into_inner()).view.clone()
}

#[tauri::command]
pub fn replay_stop(id: u64, state: State<'_, ReplayState>) {
    let mut job = state.0.lock().unwrap_or_else(|e| e.into_inner());
    if job.view.id == id && job.view.running {
        if let Some(task) = job.handle.take() { task.abort(); }
        job.view.running = false;
        job.view.status = "Симуляция остановлена. Итог без оценки.".into();
    }
}

fn update(shared: &Mutex<Job>, next: &View) {
    let mut job = shared.lock().unwrap_or_else(|e| e.into_inner());
    if job.view.id == next.id && job.view.running { job.view = next.clone(); }
}

async fn run(app: AppHandle, model: String, shared: &Mutex<Job>, id: u64, synthetic: bool) -> Result<(), String> {
    let tape = if synthetic {
        Tape::synthetic()
    } else {
        let path = crate::network_monitor::export_path(&app)?;
        tokio::task::spawn_blocking(move || Tape::load(&path)).await
            .map_err(|_| "Ошибка чтения данных монитора.".to_owned())??
    };
    let mut replay = Replay::new(tape, id);
    replay.view.synthetic = synthetic;
    if !replay.distinguishable() {
        replay.view.running = false;
        replay.view.status = "На циклах для подбора оба маршрута равны по всем критериям. Запросов к NVIDIA не было. Для проверки генерации выбери учебный стенд.".into();
        update(shared, &replay.view);
        return Ok(());
    }
    let owner = crate::dpi_lab::authorized(&app, None).await?;
    for index in 0..LIMIT {
        if index != 0 {
            replay.view.status = "Следующая генерация через 30 секунд.".into();
            update(shared, &replay.view);
            tokio::time::sleep(PERIOD).await;
            crate::dpi_lab::authorized(&app, Some(&owner)).await?;
        }
        let secret = crate::rnmd_ai::key()?;
        replay.view.calls = index + 1;
        replay.view.status = "NVIDIA генерирует программу…".into();
        update(shared, &replay.view);
        let bytes = crate::nvidia_http::post(secret.clone(), replay.request(&model)).await?;
        let code = extract(&bytes, &secret);
        drop(secret);
        replay = tokio::task::spawn_blocking(move || {
            replay.try_code(code);
            replay
        }).await.map_err(|_| "Не удалось выполнить симуляцию.".to_string())?;
        if replay.view.attempts.iter().rev().take_while(|a| a.issue.is_some()).count() >= 2 { break; }
    }
    let final_view = tokio::task::spawn_blocking(move || {
        replay.finish();
        replay.view
    }).await.map_err(|_| "Не удалось проверить результат.".to_string())?;
    update(shared, &final_view);
    Ok(())
}

#[tauri::command]
pub fn replay_start(app: AppHandle, state: State<'_, ReplayState>, model: String, consent: bool, synthetic: bool) -> Result<View,String> {
    if !consent { return Err("Подтверди отправку сводки в NVIDIA.".into()); }
    crate::rnmd_ai::validate_model(&model)?;
    let shared = state.0.clone();
    let mut job = state.0.lock().unwrap_or_else(|e| e.into_inner());
    if job.view.running { return Err("Симуляция уже идёт.".into()); }
    let id = job.view.id + 1;
    job.view = View { id, synthetic, running:true, status:"Готовлю данные симуляции…".into(), ..View::default() };
    job.handle = Some(tauri::async_runtime::spawn(async move {
        if let Err(message) = run(app, model, &shared, id, synthetic).await {
            let mut active = shared.lock().unwrap_or_else(|e| e.into_inner());
            if active.view.id == id && active.view.running {
                active.view.running = false;
                active.view.status = message;
            }
        }
    }));
    Ok(job.view.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    const DECIDE: &str = "let v0 = a_ms - b_ms; if v0 > 0 { 1 } else { 0 }";
    fn row(tick: u64) -> Value {
        let probes: Vec<_> = crate::diagnostics::NETWORK_HOSTS.iter().filter(|h| crate::dpi_lab::allowed(h))
            .map(|host| json!({"host":host,"tls_version":"TLS","elapsed_ms":100,"http_status":200,
                "outcome":"http_response","remote_address":"SECRET_ADDRESS"})).collect();
        json!({"generated_at_ms":tick*10000, "rnmd_session":1,"rnmd_active":true,
            "network_label":"PRIVATE_LABEL","rnmd_mode":"control","network_checks":probes,"rnmd_checks":probes})
    }
    fn tape() -> Tape {
        let mut tape = Tape::default();
        for tick in 1..=9 {
            let mut r = row(tick);
            for item in r["rnmd_checks"].as_array_mut().unwrap() { item["elapsed_ms"] = json!(60); }
            tape.append(&r);
        }
        tape
    }

    #[test]
    fn replay_no_signal_skips_generation_without_examining_validation() {
        let mut r = Replay::new(tape(),1);
        for f in &mut r.frames[..r.split] {
            for pair in f {
                pair[0].ok = false;
                pair[1].ok = false;
            }
        }
        assert!(!r.distinguishable());
        r.frames[1][0][0].tls = false;
        assert!(r.distinguishable());
    }
    #[test]
    fn replay_synthetic_never_requires_monitor_and_can_discriminate_programs() {
        let mut r = Replay::new(Tape::synthetic(),1);
        assert!(r.distinguishable());
        r.try_code(Ok("0".into()));
        r.try_code(Ok(DECIDE.into()));
        assert!(r.view.attempts.iter().all(|a| a.result.is_some()));
        assert_eq!(r.view.best,Some(1));
        r.finish();
        assert_eq!(r.view.validation.unwrap().total,108);
    }
    #[test]
    fn replay_uses_previous_sample_and_real_interpreter_state() {
        let mut frames:Vec<_> = tape().frames.into();
        for pair in &mut frames[1] { pair[1].ms = 300; }
        let result = program::execute(DECIDE,&frames,6).unwrap();
        assert_eq!(&result.choices[..9], &[1u8;9]);
        assert_eq!(&result.choices[9..18], &[0u8;9]);
        let result = program::execute("m0 = m0 + 1; m0 % 2", &frames,6).unwrap();
        assert_eq!(result.train.via_b,27);
        assert_eq!(result.check.via_b,9);
        assert_eq!(result.train.total,45);
    }
    #[test]
    fn replay_blocks_host_apis_invalid_operators_and_unbounded_programs() {
        let frames:Vec<_> = tape().frames.into();
        for code in ["import x", "eval(0)", "http(1)", "while true { }", "print(0)", "a_ms // comment",
            "m0 = 9999999; 1", "m0 = true; 1", "2", "1/0", "9 ** 4", "0; v0"] {
            assert!(program::execute(code,&frames,6).is_err(), "{code}");
        }
        assert!(!program::allowed(&"1".repeat(901)));
    }
    #[test]
    fn replay_no_fake_credit_or_duplicates() {
        let mut t = tape();
        for frame in &mut t.frames {
            for pair in frame { pair[0].ok = false; pair[1].ok = false; }
        }
        let mut run = Replay::new(t,1);
        run.try_code(Ok("4".into()));
        assert!(run.view.attempts[0].result.is_none());
        run.try_code(Ok(DECIDE.into()));
        run.try_code(Ok("1".into()));
        assert_eq!(run.view.attempts[2].issue,Some("repeated_choices"));
        assert_eq!(run.view.best,Some(1));
        run.finish();
        assert_eq!(run.view.validation.unwrap().http,0);
    }
    #[test]
    fn replay_held_out_data_cannot_influence_selection_or_model_input() {
        let mut a = Replay::new(tape(),1);
        let mut b = Replay::new(tape(),2);
        for frame in &mut b.frames[6..] {
            for pair in frame { pair[1].ok = false; }
        }
        for r in [&mut a,&mut b] {
            r.try_code(Ok("0".into()));
            r.try_code(Ok("1".into()));
        }
        assert_eq!(a.view.best, Some(1));
        assert_eq!(b.view.best,a.view.best);
        let body = a.request(crate::nvidia_reply::NEMOTRON);
        assert_eq!(body,b.request(crate::nvidia_reply::NEMOTRON));
        for secret in ["PRIVATE_LABEL","SECRET_ADDRESS","discord.com","youtube.com","rnmd_session"] {
            assert!(!body.to_string().contains(secret));
        }
        a.finish();
        b.finish();
        assert_eq!(a.view.validation.unwrap().http,27);
        assert_eq!(b.view.validation.unwrap().http,0);
        assert_eq!(b.view.best,Some(1));
    }
    #[test]
    fn replay_drops_local_failure_and_splits_sessions() {
        let mut t = tape();
        let mut bad = row(10);
        bad["rnmd_checks"][2]["failed_stage"] = json!("connect");
        t.append(&bad);
        assert_eq!(t.frames.len(),9);
        assert_eq!(t.excluded,1);
        let mut new = row(11);
        new["rnmd_session"] = json!(2);
        t.append(&new);
        assert_eq!(t.frames.len(),1);
        assert_eq!(t.excluded,0);
    }
    #[test]
    fn replay_accepts_only_final_code_without_private_or_extra_fields() {
        let api = |content:Value| serde_json::to_vec(&json!({"choices":[{"message":{
            "reasoning_content":"private","content":content.to_string()}}]})).unwrap();
        assert_eq!(extract(&api(json!({"code":DECIDE})),"dummy").unwrap(),DECIDE);
        assert!(extract(&api(json!({"code":"0","points":100})),"dummy").is_err());
        assert!(extract(&api(json!({"code":"dummy"})),"dummy").is_err());
    }
}
