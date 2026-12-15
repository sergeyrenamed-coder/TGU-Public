//! Session aggregates. Never include local addresses, adapter names or response bodies.
use crate::diagnostics::{DiagnosticsSnapshot, Family, NetworkCheck};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub enum Network {
    #[default]
    #[serde(rename = "Без метки")]
    Unknown,
    #[serde(rename = "Orion ТК")]
    Orion,
    #[serde(rename = "МегаФон")]
    Megafon,
    #[serde(rename = "Сеть A")]
    A,
    #[serde(rename = "Сеть B")]
    B,
}

impl Network {
    pub fn label(self) -> &'static str {
        match self {
            Self::Unknown => "Без метки", Self::Orion => "Orion ТК",
            Self::Megafon => "МегаФон", Self::A => "Сеть A", Self::B => "Сеть B",
        }
    }
}

pub fn classify(c: &NetworkCheck) -> &'static str {
    if c.outcome == "no_family_address" { return "нет адреса нужной версии IP"; }
    if c.outcome == "gateway_hello" { return "получен Hello"; }
    if c.outcome == "media_ok" { return "изображение получено"; }
    if c.failed_stage.is_none() && c.tls_http {
        return match c.http_status {
            Some(200..=299) => "HTTP 2xx",
            Some(300..=399) => "перенаправление",
            Some(400..=499) => "HTTP 4xx",
            Some(500..=599) => "HTTP 5xx",
            _ => "получен HTTP-ответ",
        };
    }
    let io = match &c.proxy {
        Some(p) => p.upstream_error,
        None => c.io_error,
    };
    match io {
        Some("reset") => return "сброс TCP",
        Some("no_route") => return "нет маршрута",
        Some("refused") => return "соединение отклонено",
        _ => {}
    }
    let timeout = c.outcome == "timeout" || io == Some("timeout");
    match c.failed_stage.as_deref() {
        Some("dns") if timeout => "таймаут DNS",
        Some("dns") => "ошибка DNS",
        Some("connect") => "ошибка локального прокси",
        Some("tcp") if timeout => "таймаут TCP",
        Some("tcp") => "ошибка TCP",
        Some("tls") if timeout => {
            if let Some(t) = c.tcp_info.latest.as_ref().filter(|_| c.tcp_info.error.is_none()) {
                if t.bytes_in == 0 && t.in_flight > 0 && t.retrans_bytes > 0 {
                    return "таймаут TLS с повторами без ответа";
                }
            }
            "таймаут TLS"
        }
        Some("tls") => "ошибка TLS",
        Some("websocket") => "нет приветствия Discord",
        Some("media") if timeout => "таймаут загрузки",
        Some("media") => "файл не прошёл проверку",
        Some("http") if timeout => "таймаут HTTP",
        Some("http") => "ошибка HTTP",
        _ => "нет результата",
    }
}

#[derive(Default, Debug, Clone, Serialize)]
pub struct Metrics {
    tcp_ms: Option<u64>,
    retrans_bytes: Option<u64>,
}

fn targets(checks: &[NetworkCheck]) -> impl Iterator<Item=&NetworkCheck> {
    checks.iter().filter(|c| crate::dpi_lab::allowed(&c.host))
}

pub fn metrics(checks: &[NetworkCheck]) -> Metrics {
    let mut times: Vec<_> = targets(checks).filter(|c| c.tcp_443).filter_map(|c| c.tcp_ms).collect();
    times.sort_unstable();
    let n = times.len();
    let tcp_ms = if n == 0 { None } else { Some((times[(n - 1) / 2] + times[n / 2]) / 2) };
    let retrans_bytes = targets(checks).filter_map(|c| c.tcp_info.latest.as_ref())
        .map(|s| u64::from(s.retrans_bytes)).reduce(|a, b| a + b);
    Metrics { tcp_ms, retrans_bytes }
}

#[derive(Default, Debug, Clone, Serialize)]
struct FamilyTally {
    total: u64,
    replies: u64,
    missing: u64,
}

#[derive(Default, Debug, Clone, Serialize)]
pub struct Row {
    network: Network,
    mode: String,
    route: String,
    cycles: u64,
    total: u64,
    replies: u64,
    ok_2xx: u64,
    tls_timeouts: u64,
    samples: u64,
    repeats: u64,
    control_total: u64,
    control_ok: u64,
    v4: FamilyTally,
    v6: FamilyTally,
    media_total: u64,
    media_ok: u64,
    ws_total: u64,
    ws_ok: u64,
    errors: BTreeMap<&'static str, u64>,
    conclusion: String,
}

impl Row {
    fn record(&mut self, snapshot: &DiagnosticsSnapshot, proxy: bool) {
        self.cycles += 1;
        let checks = if proxy { &snapshot.rnmd_checks } else { &snapshot.network_checks };
        for c in targets(checks) {
            self.total += 1;
            self.replies += u64::from(c.tls_http);
            self.ok_2xx += u64::from(matches!(c.http_status, Some(200..=299)));
            self.tls_timeouts += u64::from(c.failed_stage.as_deref() == Some("tls") && c.outcome == "timeout");
            if let Some(sample) = &c.tcp_info.latest {
                self.samples += 1;
                self.repeats += u64::from(sample.retrans_bytes > 0);
            }
            if c.failed_stage.is_some() {
                *self.errors.entry(classify(c)).or_default() += 1;
            }
        }
        if !proxy {
            for c in checks.iter().filter(|c| matches!(c.host.as_str(), "example.com" | "www.cloudflare.com")) {
                self.control_total += 1;
                self.control_ok += u64::from(matches!(c.http_status, Some(200..=299)));
            }
        }
        for c in snapshot.extended_checks.iter().filter(|c| c.proxy.is_some() == proxy) {
            if c.media {
                self.media_total += 1;
                self.media_ok += u64::from(c.outcome == "media_ok");
            }
            if let Some(family) = c.family {
                let tally = if family == Family::IPv4 { &mut self.v4 } else { &mut self.v6 };
                tally.total += 1;
                tally.replies += u64::from(c.tls_http);
                tally.missing += u64::from(c.outcome == "no_family_address");
            }
        }
        for c in snapshot.gateway_checks.iter().filter(|c| c.proxy.is_some() == proxy) {
            self.ws_total += 1;
            self.ws_ok += u64::from(c.outcome == "gateway_hello");
        }
        self.conclusion = if let Some((reason, count)) = self.errors.iter().max_by_key(|(_, n)| **n) {
            format!("Чаще всего встречается {reason} ({count} из {}).", self.total)
        } else if self.ok_2xx < self.total {
            "Все узлы ответили. Часть ответов вне диапазона 2xx.".into()
        } else {
            "Все основные запросы получили ответ 2xx.".into()
        };
        if self.control_total > 0 && self.control_ok == 0 {
            self.conclusion.push_str(" Проверь подключение, контрольные сайты тоже не вернули 2xx.");
        }
    }
}

#[derive(Default, Debug, Clone, Serialize)]
pub struct Report {
    pub rows: Vec<Row>,
    pub comparisons: Vec<String>,
}

impl Report {
    pub fn record(&mut self, network: Network, mode: &str, snapshot: &DiagnosticsSnapshot) {
        for proxy in [false, true] {
            if proxy && snapshot.rnmd_checks.is_empty() { continue; }
            let route = if proxy { "RNMD" } else { "Напрямую" };
            let index = self.rows.iter().position(|r| r.network == network && r.mode == mode && r.route == route)
                .unwrap_or_else(|| {
                    self.rows.push(Row { network, mode: mode.to_owned(), route: route.into(), ..Default::default() });
                    self.rows.len() - 1
                });
            self.rows[index].record(snapshot, proxy);
        }
        self.comparisons.clear();
        for (i, a) in self.rows.iter().enumerate() {
            if a.network == Network::Unknown || a.total == 0 { continue; }
            for b in &self.rows[..i] {
                if b.network == Network::Unknown || a.network == b.network || a.mode != b.mode
                    || a.route != b.route || b.total == 0 { continue; }
                self.comparisons.push(format!(
                    "{} · {} · доля таймаутов TLS — {} {:.1}% ({} циклов), {} {:.1}% ({} циклов).",
                    a.mode, a.route, b.network.label(), 100.0 * b.tls_timeouts as f64 / b.total as f64,
                    b.cycles, a.network.label(), 100.0 * a.tls_timeouts as f64 / a.total as f64, a.cycles,
                ));
            }
        }
    }

    pub fn text(&self, generated_at_ms: u64) -> String {
        use std::fmt::Write;
        let when = chrono::DateTime::from_timestamp_millis(generated_at_ms as i64)
            .map(|t| t.format("%d.%m.%Y %H:%M UTC").to_string()).unwrap_or_default();
        let mut out = format!("RNMD {} · Сетевой отчёт за сеанс · {when}\nYouTube и Discord · названия сетей выбраны вручную\n\n", crate::RNMD_VERSION);
        if self.comparisons.is_empty() {
            out.push_str("Для сравнения выбери две разные сети в одном режиме до закрытия приложения.\n");
        }
        for line in &self.comparisons { let _ = writeln!(out, "{line}"); }
        for r in &self.rows {
            let _ = writeln!(out, "\n{} · {} · {} · циклов {}\n{}", r.network.label(), r.mode, r.route, r.cycles, r.conclusion);
            let _ = writeln!(out, "Основные пробы — HTTP {}/{}, из них 2xx {}, таймаутов TLS {}.",
                r.replies, r.total, r.ok_2xx, r.tls_timeouts);
            let _ = writeln!(out, "Соединений с повторами TCP — {} из {} с доступными счётчиками.", r.repeats, r.samples);
            for (reason, count) in &r.errors { let _ = writeln!(out, "  {reason} — {count}"); }
            if r.control_total > 0 { let _ = writeln!(out, "Контрольные сайты 2xx — {}/{}.", r.control_ok, r.control_total); }
            for (name, f) in [("IPv4", &r.v4), ("IPv6", &r.v6)] {
                if f.total > 0 { let _ = writeln!(out, "{name} — HTTP {}/{}, без адреса {}.", f.replies, f.total, f.missing); }
            }
            if r.media_total > 0 { let _ = writeln!(out, "Проверено изображений — {}/{}.", r.media_ok, r.media_total); }
            if r.ws_total > 0 { let _ = writeln!(out, "Приветствие Discord — {}/{}.", r.ws_ok, r.ws_total); }
        }
        out.push_str("\nHTTP учитывает любой код ответа. Проверка изображений не подтверждает воспроизведение видео. Таймаут не устанавливает причину потери данных.\n");
        out.replace('\n', "\r\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_only_like_routes_and_ignores_missing_addresses_in_main_counts() {
        let c = NetworkCheck { host: "discord.com".into(), failed_stage: Some("tls".into()),
            outcome: "timeout".into(), local_address: Some("192.0.2.5".into()), ..Default::default() };
        assert_eq!(classify(&c), "таймаут TLS");
        let v6 = NetworkCheck { host: c.host.clone(), family: Some(Family::IPv6),
            outcome: "no_family_address".into(), ..Default::default() };
        let s = DiagnosticsSnapshot { network_checks: vec![c], extended_checks: vec![v6], ..Default::default() };
        let mut r = Report::default();
        r.record(Network::Orion, "control", &s);
        r.record(Network::Megafon, "paced", &s);
        assert!(r.comparisons.is_empty());
        r.record(Network::Megafon, "control", &s);
        assert_eq!(r.comparisons.len(), 1);
        assert_eq!((r.rows[0].total, r.rows[0].v6.missing), (1, 1));
        assert!(!r.text(0).contains("192.0.2.5"));
        assert!(metrics(&s.network_checks).retrans_bytes.is_none());
    }

    #[test]
    fn latency_uses_successful_tcp_only() {
        let checks: Vec<_> = [2, 20, 6, 1500].into_iter().map(|ms| NetworkCheck {
            host: "www.youtube.com".into(), tcp_443: ms != 1500, tcp_ms: Some(ms), ..Default::default()
        }).collect();
        assert_eq!(metrics(&checks).tcp_ms, Some(6));
    }
}
