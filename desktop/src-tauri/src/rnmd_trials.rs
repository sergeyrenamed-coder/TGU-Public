//! Finite experiments using only signed-off monitor operations. No free-form model output here.
use super::{DiagnosticsSnapshot, NetworkCheck, Plan};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::{collections::VecDeque, path::Path};

const MEMORY: usize = 8;
const TARGETS: usize = 9;

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
struct Coverage { tls: u16, http: u16 }

impl Coverage {
    fn mark(&mut self, bit: u16, check: &NetworkCheck) {
        if check.tls_version.is_some() { self.tls |= bit; }
        if matches!(check.http_status, Some(200..=299)) { self.http |= bit; }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
struct Sample { direct: Coverage, proxy: Coverage }

// Bit positions follow the fixed target list, independent of completion order.
// Only aggregate counts go into memory and the outbound model request.
fn measure(snapshot: &DiagnosticsSnapshot, plan: Plan) -> Result<Sample, &'static str> {
    let mut sample = Sample::default();
    let mut count = 0;
    for &host in crate::diagnostics::NETWORK_HOSTS {
        let direct = snapshot.network_checks.iter().find(|c| c.host == host)
            .ok_or("не хватает прямых проб")?;
        if matches!(host, "example.com" | "www.cloudflare.com") && !matches!(direct.http_status, Some(200..=299)) {
            return Err("недоступен контрольный сайт");
        }
        if !crate::dpi_lab::allowed(host) { continue; }
        let proxy = snapshot.rnmd_checks.iter().find(|c| c.host == host)
            .ok_or("не хватает проб RNMD")?;
        if proxy.failed_stage.as_deref() == Some("connect") { return Err("сбой локального CONNECT"); }
        if !direct.tcp_443 || !proxy.tcp_443 { return Err("не все подключения дошли до TLS"); }
        let trace = proxy.proxy.as_ref().ok_or("нет данных исполнителя")?;
        if trace.modified || trace.error.is_some() || trace.paced_ms.is_none()
            || trace.applied_plan != Some(plan) || trace.paced_writes != u64::from(plan.parts) {
            return Err("исполнение плана не подтверждено");
        }
        if count >= TARGETS { return Err("изменился состав целей"); }
        sample.direct.mark(1 << count, direct);
        sample.proxy.mark(1 << count, proxy);
        count += 1;
    }
    if count != TARGETS || snapshot.rnmd_checks.len() != count { return Err("неполный набор целей"); }
    Ok(sample)
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct Score {
    pub plan: Plan,
    pub before_tls: u32,
    pub after_tls: u32,
    pub before_http: u32,
    pub after_http: u32,
    pub points: i32,
}
impl Score {
    fn compare(plan: Plan, before: Coverage, after: Coverage) -> Self {
        let (before_tls, after_tls) = (before.tls.count_ones(), after.tls.count_ones());
        let (before_http, after_http) = (before.http.count_ones(), after.http.count_ones());
        let points = 100 * (after_http as i32 - before_http as i32)
            + 10 * (after_tls as i32 - before_tls as i32);
        Self { plan, before_tls, after_tls, before_http, after_http, points }
    }
}

#[derive(Default, Clone, Serialize)]
pub(super) struct Lab {
    pub baseline: u8,
    pub verified: u8,
    pub attempts: u8,
    pub scored: u8,
    pub skipped: u16,
    pub holds: u8,
    pub memory: VecDeque<Score>,
    pub storage_ok: bool,
    pub note: String,
    #[serde(skip)]
    control: Option<Sample>,
    #[serde(skip)]
    previous: Option<Sample>,
    #[serde(skip)]
    pub seen: Vec<Plan>,
    #[serde(skip)]
    pub unscored: Vec<Plan>,
}

impl Lab {
    pub fn reset_window(&mut self) {
        self.baseline = 0;
        self.verified = 0;
        self.attempts = 0;
        self.control = None;
        self.previous = None;
    }

    pub fn proposal(&mut self, plan: Plan) -> bool {
        let why = if plan == Plan::BASE {
            "Предложен контрольный режим."
        } else if self.unscored.contains(&plan) {
            "Для этого плана не хватило данных в текущей серии."
        } else if self.seen.contains(&plan) {
            "Этот вариант уже проверен в серии."
        } else if self.baseline < 2 {
            "Контрольные данные устарели."
        } else {
            self.holds = 0;
            self.note = "План принят. Жду подтверждения от исполнителя.".into();
            return true;
        };
        self.holds += 1;
        self.skipped += 1;
        self.note = format!("{why} Без оценки.");
        if self.holds >= 2 { self.note.push_str(" Два пропуска подряд. Запросы остановлены."); }
        false
    }

    pub fn abort(&mut self, why: &str) {
        self.skipped = self.skipped.saturating_add(1);
        self.reset_window();
        self.note = format!("Без оценки — {why}. Возврат к контролю.");
    }

    // True means that the candidate ended and the caller must restore the control.
    pub fn observe(&mut self, plan: Plan, snapshot: &DiagnosticsSnapshot) -> (bool, Option<Score>) {
        let measurement = measure(snapshot, plan);
        if plan == Plan::BASE {
            match measurement {
                Ok(sample) => {
                    self.baseline = if self.control == Some(sample) { 2 } else { 1 };
                    self.control = Some(sample);
                    if self.holds == 0 { self.note = format!("Контроль · {}/2 стабильных циклов.", self.baseline); }
                }
                Err(why) => {
                    self.reset_window();
                    self.note = format!("Контроль пропущен — {why}. Жду новые замеры.");
                }
            }
            return (false, None);
        }

        self.attempts += 1;
        let Some(base) = self.control.filter(|_| self.baseline == 2) else {
            self.unscored.push(plan);
            self.abort("потерян контрольный замер");
            return (true, None);
        };
        let reason = match measurement {
            Ok(current) if current.direct == base.direct => {
                if self.previous == Some(current) {
                    let result = Score::compare(plan, base.proxy, current.proxy);
                    self.scored += 1;
                    self.seen.push(plan);
                    self.memory.push_front(result);
                    self.memory.truncate(MEMORY);
                    self.note = format!("Оценка {:+} · TLS {} → {} · HTTP 2xx {} → {}. Возврат к контролю.",
                        result.points, result.before_tls, result.after_tls, result.before_http, result.after_http);
                    self.reset_window();
                    return (true, Some(result));
                }
                self.previous = Some(current);
                self.verified = 1;
                "нужен второй совпадающий замер"
            }
            other => {
                self.previous = None;
                self.verified = 0;
                other.err().unwrap_or("изменился прямой маршрут")
            }
        };
        if self.attempts >= 3 {
            self.unscored.push(plan);
            self.abort(reason);
            return (true, None);
        }
        self.note = format!("Попытка {}/3 · {reason}. Пока без оценки.", self.attempts);
        (false, None)
    }
}

// One short-lived connection per load/save, always off the async executor.
// Stored values are typed numeric data. They cannot be applied as a plan.
pub(super) fn memory(path: &Path, network: &str, save: Option<Score>) -> Result<VecDeque<Score>, ()> {
    let mut db = Connection::open(path).map_err(|_| ())?;
    db.busy_timeout(std::time::Duration::from_millis(500)).map_err(|_| ())?;
    db.execute_batch("CREATE TABLE IF NOT EXISTS trials_v1 (
        id INTEGER PRIMARY KEY, network TEXT NOT NULL, result TEXT NOT NULL
    )").map_err(|_| ())?;
    if let Some(score) = save {
        let tx = db.transaction().map_err(|_| ())?;
        let body = serde_json::to_string(&score).map_err(|_| ())?;
        tx.execute("INSERT INTO trials_v1(network,result) VALUES (?1,?2)", params![network,body]).map_err(|_| ())?;
        tx.execute("DELETE FROM trials_v1 WHERE network=?1 AND id NOT IN
            (SELECT id FROM trials_v1 WHERE network=?1 ORDER BY id DESC LIMIT 100)", [network]).map_err(|_| ())?;
        tx.commit().map_err(|_| ())?;
    }
    let mut query = db.prepare("SELECT result FROM trials_v1 WHERE network=?1 ORDER BY id DESC LIMIT ?2").map_err(|_| ())?;
    let rows = query.query_map(params![network, MEMORY as i64], |r| r.get::<_, String>(0)).map_err(|_| ())?;
    let mut scores = VecDeque::new();
    for row in rows {
        let score: Score = serde_json::from_str(&row.map_err(|_| ())?).map_err(|_| ())?;
        scores.push_back(score);
    }
    Ok(scores)
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::{Controller, Decision, experiment_body, Observation};
    use crate::diagnostics::ProxyDetails;

    const NEXT: Plan = Plan { parts: 3, gap_ms: 1 };

    fn frame(plan: Plan, success: bool) -> DiagnosticsSnapshot {
        let mut frame = DiagnosticsSnapshot::default();
        for &host in crate::diagnostics::NETWORK_HOSTS {
            let check = NetworkCheck {
                host: host.into(), tcp_443: true, tls_version: Some("TLS".into()),
                http_status: Some(200), ..Default::default()
            };
            frame.network_checks.push(check.clone());
            if crate::dpi_lab::allowed(host) {
                let mut probe = check;
                probe.proxy = Some(ProxyDetails {
                    applied_plan: Some(plan), paced_writes: plan.parts.into(), paced_ms: Some(7),
                    ..Default::default()
                });
                if !success && host == "www.youtube.com" {
                    probe.http_status = None;
                    probe.tls_version = None;
                    probe.failed_stage = Some("tls".into());
                    probe.outcome = "timeout".into();
                }
                frame.rnmd_checks.push(probe);
            }
        }
        frame
    }

    fn proposal(plan: Plan) -> Decision {
        Decision { plan, goal: "test", reason: "compare".into(), explanation: None }
    }

    #[test]
    fn score_only_after_verified_execution_then_rollback_and_feedback() {
        for (before, after, points) in [(false,true,110), (true,false,-110), (true,true,0)] {
            let c = Controller::init("test/model".into());
            c.begin(1);
            let mut s = c.state();
            let control = frame(Plan::BASE, before);
            let candidate = frame(NEXT, after);
            for _ in 0..2 { assert!(s.evaluate(&control).is_none()); }
            assert_eq!(s.view.lab.baseline, 2);
            s.apply(Ok(proposal(NEXT)));
            assert_eq!(s.view.plan, NEXT);
            assert!(s.evaluate(&candidate).is_none());
            assert!(s.view.lab.memory.is_empty());
            let result = s.evaluate(&candidate).unwrap();
            assert_eq!(result.points, points);
            assert_eq!(s.view.plan, Plan::BASE);
            assert_eq!(s.view.lab.baseline, 0);
            let data = [Observation::new(&control, Plan::BASE)];
            let request = experiment_body("test/model", &data, false, &s.view.lab);
            let payload: serde_json::Value = serde_json::from_str(request["messages"][1]["content"].as_str().unwrap()).unwrap();
            assert_eq!(payload["evaluations"][0]["points"], points);
            assert!(!payload.to_string().contains("youtube"));
            assert!(!s.view.lab.proposal(NEXT));
            assert_eq!(s.view.lab.scored, 1);
        }
    }

    #[test]
    fn missing_receipts_outages_and_unstable_direct_never_get_a_score() {
        for case in 0..6 {
            let mut lab = Lab::default();
            let control = frame(Plan::BASE, false);
            lab.observe(Plan::BASE, &control);
            lab.observe(Plan::BASE, &control);
            assert!(lab.proposal(NEXT));
            let mut probe = frame(NEXT, true);
            match case {
                0 => probe.rnmd_checks[0].proxy.as_mut().unwrap().applied_plan = Some(Plan::BASE),
                1 => probe.rnmd_checks[0].proxy.as_mut().unwrap().paced_writes = 1,
                2 => probe.rnmd_checks[0].failed_stage = Some("connect".into()),
                3 => probe.network_checks.iter_mut().find(|c| c.host == "discord.com").unwrap().http_status = None,
                4 => probe.network_checks.iter_mut().find(|c| c.host == "example.com").unwrap().http_status = None,
                _ => probe.rnmd_checks.clear(),
            }
            for i in 1..=3 {
                assert_eq!(lab.observe(NEXT, &probe), (i == 3, None));
            }
            assert_eq!((lab.scored,lab.skipped), (0,1));
            assert!(lab.memory.is_empty());
            assert_eq!(lab.unscored, vec![NEXT]);
        }
    }

    #[test]
    fn real_connect_timeout_is_skipped_then_two_valid_repeats_can_score() {
        let mut lab = Lab::default();
        let control = frame(Plan::BASE, false);
        let mut outage = frame(NEXT, false);
        for p in &mut outage.rnmd_checks {
            p.failed_stage = Some("connect".into());
            p.tcp_443 = false;
            p.proxy = Some(ProxyDetails::default());
        }
        for _ in 0..2 { lab.observe(Plan::BASE, &control); }
        assert!(lab.proposal(NEXT));
        assert_eq!(lab.observe(NEXT, &outage), (false, None));
        assert_eq!(lab.observe(NEXT, &frame(NEXT,true)), (false, None));
        assert_eq!(lab.observe(NEXT, &frame(NEXT,true)).1.unwrap().points, 110);
    }

    #[test]
    fn interruption_and_holds_do_not_spend_points() {
        let c = Controller::init("test/model".into());
        c.begin(1);
        {
            let mut s = c.state();
            for _ in 0..2 { s.evaluate(&frame(Plan::BASE, true)); }
            s.apply(Ok(proposal(NEXT)));
            s.evaluate(&frame(NEXT,false));
        }
        c.pause();
        assert_eq!(c.plan(), Plan::BASE);
        assert!(c.view().lab.memory.is_empty());
        c.begin(2);
        let mut s = c.state();
        for _ in 0..2 { s.apply(Ok(proposal(Plan::BASE))); }
        assert!(!s.due());
        assert_eq!(s.view.lab.scored, 0);
    }

    #[test]
    fn sqlite_round_trip_is_bounded_and_network_specific() {
        let path = std::env::temp_dir().join(format!("rnmd-{}.db", rand::random::<u64>()));
        let score = Score::compare(NEXT, Coverage::default(), Coverage { tls: 1, http: 1 });
        for _ in 0..10 { memory(&path, "A", Some(score)).unwrap(); }
        let loaded = memory(&path, "A", None).unwrap();
        assert_eq!(loaded.len(), MEMORY);
        assert_eq!(loaded.front(), Some(&score));
        assert!(memory(&path, "B", None).unwrap().is_empty());
        std::fs::remove_file(path).unwrap();
    }
}
