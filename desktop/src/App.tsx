import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { getVersion } from "@tauri-apps/api/app";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { Activity, Bookmark, ChevronRight, CircleHelp, ExternalLink, LayoutDashboard, LoaderCircle, Power, RefreshCw, Server, Settings, X, PanelLeftClose, PanelLeftOpen, UserRound, LogOut, Minus, Square } from "lucide-react";

type Section = "overview" | "diagnostics" | "settings" | "account" | "about" | "dpi";
type ReferenceProfile = { id: string; label: string; description: string };
type ReferenceStatus = { active: boolean; available: boolean; directory: string; bundle: string; profiles: ReferenceProfile[]; strategy: string | null; message: string; exit_code: number | null; output: string };
type HttpsCheck = { name: string; elapsed_ms: number; http_status: number | null; error: string | null };
type RnmdDevice = { id: string; device_name: string; platform: string; last_seen_at: string };
type RnmdOrder = { id: string; product_code: string; status: string; currency: string; amount_minor: number; created_at: string };
type RnmdAccount = { user_id: string; display_name: string; telegram_username: string | null; avatar_url: string | null; devices: RnmdDevice[]; orders: RnmdOrder[]; has_tgu_plus: boolean };
type EngineStatus = {
  engine_ready: boolean;
  upstream_healthy: boolean;
  telegram_connected: boolean;
  endpoint: string;
  selected_upstream: string | null;
  current_route: string;
  active_connections: number;
  last_error: string | null;
  connections_total: number;
  websocket_connections: number;
  cloudflare_connections: number;
  tcp_fallback_connections: number;
  failed_connections: number;
  bytes_up: number;
  bytes_down: number;
  uptime_seconds: number;
  last_check_epoch_ms: number | null;
  last_check_latency_ms: number | null;
  failure_streak: number;
  switch_count: number;
  standby_count: number;
  standby_scanning: boolean;
};
type NetworkCheck = {
  classification: string;
  tcp_info: {
    latest: null | {
      rtt_us: number; mss: number; in_flight: number; retrans_bytes: number;
      bytes_out: number; bytes_in: number; timeout_episodes: number; dup_acks: number;
      age_ms: number;
    };
    error: string | null;
  };
  io_error: string | null;
  os_error: number | null;
  websocket: boolean;
  dns_ms: number | null;
  tcp_ms: number | null;
  connect_ms: number | null;
  tls_ms: number | null;
  http_ms: number | null;
  tls_version: string | null;
  cipher: string | null;
  remote_address: string | null;
  adapter_name: string | null;
  proxy?: {
    stage: string;
    attempts: string[];
    upstream_error: string | null;
    upstream_os_error: number | null;
    upstream_eof: boolean;
    first_record_type: string | null;
    bytes_up: number;
    bytes_down: number;
    modified: boolean;
    paced_writes: number;
    paced_ms: number | null;
    first_reply_ms: number | null;
    error: string | null;
  };
  failed_stage: string | null;
  host: string; tcp_443: boolean; tls_http: boolean; http_status: number | null;
  elapsed_ms: number; detail: string; outcome: string;
};
type DcPortCheck = {
  dc_label: string; address: string; address_family: string; source: string;
  port: number; reachable: boolean; elapsed_ms: number; detail: string; outcome: string;
};
type DiagnosticsSnapshot = {
  generated_at_ms: number;
  network_checks: NetworkCheck[];
  dc_checks: DcPortCheck[];
  network_successes: number;
  network_total: number;
  dc_successes: number;
  dc_total: number;
};
type DesktopSettings = {
  auto_failover_enabled: boolean;
  check_interval_seconds: number;
  failure_threshold: number;
  catalog_refresh_minutes: number;
  failed_profile_cooldown_seconds: number;
  switch_cooldown_seconds: number;
  auto_optimize_connection: boolean;
  direct_only: boolean;
  cloudflare_websocket_enabled: boolean;
  direct_websocket_first: boolean;
  websocket_ping_interval_seconds: number;
  community_feedback_enabled: boolean;
  community_feedback_preference_set: boolean;
  telegram_proxy_link_fingerprint: string | null;
};
const nav: { id: Section; label: string; icon: typeof LayoutDashboard }[] = [
  { id: "overview", label: "Главная", icon: LayoutDashboard },
  { id: "diagnostics", label: "Диагностика", icon: Activity }
];
const initialStatus: EngineStatus = {
  engine_ready: false, upstream_healthy: false, telegram_connected: false,
  endpoint: "127.0.0.1:1443", selected_upstream: null,
  current_route: "Движок остановлен", active_connections: 0, last_error: null,
  connections_total: 0, websocket_connections: 0, cloudflare_connections: 0,
  tcp_fallback_connections: 0, failed_connections: 0, bytes_up: 0, bytes_down: 0,
  uptime_seconds: 0, last_check_epoch_ms: null, last_check_latency_ms: null,
  failure_streak: 0, switch_count: 0, standby_count: 0, standby_scanning: false
};

// Monochrome bypass-arrow mark, adapted as a crisp vector for small UI sizes.
function DpiIcon({ size = 24, className }: { size?: number; className?: string }) {
  return <svg width={size} height={size} viewBox="0 0 32 32" fill="none" className={className} aria-hidden="true" stroke="currentColor" strokeWidth="2.6" strokeLinecap="round" strokeLinejoin="round">
    <path d="M2 18h4c4 0 4-8 9-8h3c5 0 5 8 9 8h3m-4-4 4 4-4 4"/>
    <rect x="11" y="17" width="10" height="8" rx="1"/>
    <path d="m12 23 5-5m0 6 3-3" strokeWidth="1.6"/>
  </svg>;
}

function App() {
  const [section, setSection] = useState<Section>("overview");
  const [sidebarExpanded, setSidebarExpanded] = useState(false);
  const [appVersion, setAppVersion] = useState("0.4.8");
  const [rnmdAccount, setRnmdAccount] = useState<RnmdAccount | null>(null);
  const [rnmdBusy, setRnmdBusy] = useState(false);
  const [reference, setReference] = useState<ReferenceStatus | null>(null);
  const [dpiBusy, setDpiBusy] = useState(false);
  const [dpiError, setDpiError] = useState<string | null>(null);
  const [dpiProgress, setDpiProgress] = useState<{ current: number; total: number; label: string } | null>(null);
  const [dpiSummary, setDpiSummary] = useState("");
  const dpiRequest = useRef<"run" | "keep" | "stop">("run");
  const dpiTask = useRef(false);
  const [dpiWinner, setDpiWinner] = useState<string | null>(null);
  const [dpiStopping, setDpiStopping] = useState(false);
  const flowsealProfiles = reference?.profiles.filter(profile => profile.id.startsWith("flowseal-")) ?? [];

  useEffect(() => {
    if (section !== "dpi") return;
    let live = true;
    const poll = async () => {
      try {
        const current = await invoke<ReferenceStatus>("dpi_reference_status");
        if (live) setReference(current);
      } catch {}
    };
    void poll();
    const timer = window.setInterval(() => void poll(), 1500);
    return () => { live = false; window.clearInterval(timer); };
  }, [section]);

  async function toggleDpi() {
    // One coordinator owns all start/stop transitions, including cancellation.
    if (dpiTask.current) {
      dpiRequest.current = "stop";
      setDpiStopping(true);
      return;
    }
    dpiTask.current = true;
    dpiRequest.current = "run";
    setDpiBusy(true);
    setDpiStopping(false);
    setDpiError(null);
    setDpiSummary("");
    setDpiProgress(null);
    setDpiWinner(null);
    let activeId: string | null = null;
    type Score = { id: string; label: string; successes: number; latency: number };
    let best: Score | null = null;
    const intent = () => dpiRequest.current;
    const pause = async (ms: number) => {
      for (let elapsed = 0; elapsed < ms && intent() === "run"; elapsed += 200) {
        await new Promise(resolve => window.setTimeout(resolve, Math.min(200, ms - elapsed)));
      }
    };
    const stop = async () => {
      const current = await invoke<ReferenceStatus>("dpi_reference_stop");
      setReference(current);
      activeId = null;
      if (current.active) throw new Error("Не удалось остановить DPI.");
    };
    const activate = async (id: string) => {
      if (intent() === "stop") return;
      const current = await invoke<ReferenceStatus>("dpi_reference_status");
      if (current.active && current.strategy === id) {
        activeId = id;
        setReference(current);
        return;
      }
      if (current.active) await stop();
      if (intent() === "stop") return;
      const next = await invoke<ReferenceStatus>("dpi_reference_start", { strategy: id });
      setReference(next);
      activeId = next.active ? id : null;
      if (!next.active) throw new Error(next.message || "Не удалось запустить DPI.");
      if (intent() === "stop") await stop();
    };
    try {
      const current = await invoke<ReferenceStatus>("dpi_reference_status");
      setReference(current);
      activeId = current.active ? current.strategy : null;
      if (current.active) {
        await stop();
        setDpiSummary("DPI выключен.");
        return;
      }
      const candidates = current.profiles.filter(profile => profile.id.startsWith("flowseal-"));
      if (!current.available || candidates.length === 0) throw new Error("Компонент DPI не найден. Переустанови TGU Desktop.");
      const reachable = (check?: HttpsCheck) => {
        const status = check?.http_status;
        return status !== null && status !== undefined && status >= 200 && status < 400;
      };
      const baseline = await invoke<HttpsCheck[]>("dpi_reference_check");
      if (intent() !== "run") return;
      if (!reachable(baseline.find(check => check.name === "Control"))) throw new Error("Контрольный сайт недоступен. Проверь интернет-соединение.");
      const baselineNames = new Set(baseline.filter(check => check.name !== "Control" && reachable(check)).map(check => check.name));
      if (baselineNames.size === 2) {
        setDpiSummary("YouTube и Discord уже отвечают напрямую.");
        return;
      }
      let lastFailure = "";
      for (let index = 0; index < candidates.length && intent() === "run"; index++) {
        const candidate = candidates[index];
        // Give the user a usable connection before the next system-wide trial.
        if (best) await pause(5000);
        if (intent() !== "run") break;
        setDpiProgress({ current: index + 1, total: candidates.length, label: candidate.label });
        try {
          await activate(candidate.id);
          if (intent() !== "run") break;
          const checks = await invoke<HttpsCheck[]>("dpi_reference_check");
          if (intent() !== "run") break;
          const running = await invoke<ReferenceStatus>("dpi_reference_status");
          setReference(running);
          const targets = checks.filter(check => check.name !== "Control" && reachable(check));
          const names = new Set(targets.map(check => check.name));
          const successes = names.size;
          const latency = targets.reduce((sum, check) => sum + check.elapsed_ms, 0);
          const eligible = running.active && running.strategy === candidate.id
            && reachable(checks.find(check => check.name === "Control"))
            && successes > baselineNames.size && [...baselineNames].every(name => names.has(name));
          if (eligible && (!best || successes > best.successes || (successes === best.successes && latency < best.latency))) {
            best = { id: candidate.id, label: candidate.label, successes, latency };
            setDpiWinner(best.label);
            setDpiSummary("Стратегия: " + best.label);
          }
        } catch (error) {
          lastFailure = String(error);
        }
        // Never run overlapping WinDivert profiles. Restore the winner after
        // every unsuccessful trial; the next candidate runs separately.
        if (intent() === "stop") break;
        if (best) await activate(best.id);
        else if (activeId !== null) await stop();
      }
      if (intent() === "stop") {
        await stop();
        setDpiSummary("DPI выключен.");
        return;
      }
      if (!best) {
        await stop();
        if (intent() === "keep") return;
        throw new Error("Рабочая стратегия не найдена." + (lastFailure ? " " + lastFailure : ""));
      }
      await activate(best.id);
      if (intent() === "stop") {
        await stop();
        setDpiSummary("DPI выключен.");
      } else {
        setDpiSummary("Стратегия: " + best.label);
      }
    } catch (error) {
      // Fail closed rather than leave an unverified candidate running.
      try { await stop(); } catch (stopError) { setDpiError(String(error) + " · " + String(stopError)); return; }
      setDpiError(String(error));
    } finally {
      dpiTask.current = false;
      setDpiBusy(false);
      setDpiStopping(false);
      setDpiProgress(null);
      setDpiWinner(null);
    }
  }

  function cancelDpiAuto() {
    dpiRequest.current = dpiWinner ? "keep" : "stop";
    if (!dpiWinner) setDpiStopping(true);
  }

  useEffect(() => {
    if (!rnmdAccount?.has_tgu_plus) {
      if (dpiTask.current) dpiRequest.current = "stop";
      if (section === "dpi") setSection("overview");
    }
  }, [rnmdAccount?.has_tgu_plus, section]);
  const [rnmdLoading, setRnmdLoading] = useState(true);
  const [rnmdError, setRnmdError] = useState<string | null>(null);
  const [status, setStatus] = useState<EngineStatus>(initialStatus);
  const [checking, setChecking] = useState(false);
  const [backendAvailable, setBackendAvailable] = useState(false);
  const [diagnostics, setDiagnostics] = useState<DiagnosticsSnapshot | null>(null);
  const [diagnosticsRunning, setDiagnosticsRunning] = useState(false);
  const [desktopSettings, setDesktopSettings] = useState<DesktopSettings | null>(null);
  const [settingsLoading, setSettingsLoading] = useState(false);
  const [settingsSaving, setSettingsSaving] = useState(false);
  const [engineBusy, setEngineBusy] = useState(false);
  const [notice, setNotice] = useState<{ kind: "info" | "success" | "error"; text: string } | null>(null);
  useEffect(() => {
    if (!notice || notice.kind === "error") return;
    const timer = window.setTimeout(() => setNotice(null), 6000);
    return () => window.clearTimeout(timer);
  }, [notice]);
  const defaultSettings: DesktopSettings = {
    auto_failover_enabled: false,
    check_interval_seconds: 60,
    failure_threshold: 3,
    catalog_refresh_minutes: 5,
    failed_profile_cooldown_seconds: 600,
    switch_cooldown_seconds: 90,
    auto_optimize_connection: false,
    direct_only: true,
    cloudflare_websocket_enabled: false,
    direct_websocket_first: true,
    websocket_ping_interval_seconds: 180,
    community_feedback_enabled: false,
    community_feedback_preference_set: true,
    telegram_proxy_link_fingerprint: null
  };

  async function reloadRnmd() {
    setRnmdLoading(true);
    setRnmdError(null);
    try {
      setRnmdAccount(await invoke<RnmdAccount | null>("rnmd_status"));
    } catch (error) {
      setRnmdError(String(error));
    } finally {
      setRnmdLoading(false);
    }
  }

  async function loginRnmd() {
    if (dpiTask.current) dpiRequest.current = "stop";
    setRnmdBusy(true);
    setRnmdError(null);
    try {
      setRnmdAccount(await invoke<RnmdAccount>("rnmd_login"));
      setNotice({ kind: "success", text: "Вход в RNMD ID выполнен." });
    } catch (error) {
      setRnmdError(String(error));
    } finally {
      setRnmdBusy(false);
    }
  }

  async function logoutRnmd() {
    if (dpiTask.current) dpiRequest.current = "stop";
    setRnmdBusy(true);
    try {
      await invoke("rnmd_logout");
      setRnmdAccount(null);
      setRnmdError(null);
      setNotice({ kind: "info", text: "Вы вышли из RNMD ID. TGU продолжает работать без аккаунта." });
    } catch (error) {
      setRnmdError(String(error));
    } finally {
      setRnmdBusy(false);
    }
  }

  useEffect(() => {
    void getVersion().then(setAppVersion).catch(() => {});
    void reloadRnmd();
  }, []);

  function formatBytes(value: number): string {
    if (value < 1024) return `${value} B`;
    if (value < 1024 * 1024) return `${(value / 1024).toFixed(1)} KB`;
    if (value < 1024 * 1024 * 1024) return `${(value / (1024 * 1024)).toFixed(1)} MB`;
    return `${(value / (1024 * 1024 * 1024)).toFixed(2)} GB`;
  }

  function formatDuration(seconds: number): string {
    const hours = Math.floor(seconds / 3600);
    const minutes = Math.floor((seconds % 3600) / 60);
    const rest = seconds % 60;
    return hours > 0 ? `${hours} ч ${minutes} мин` : minutes > 0 ? `${minutes} мин ${rest} с` : `${rest} с`;
  }

  async function loadSettings() {
    setSettingsLoading(true);
    try {
      setDesktopSettings(await invoke<DesktopSettings>("settings_load"));
    } catch (error) {
      setNotice({ kind: "error", text: `Не удалось загрузить настройки: ${String(error)}` });
      setDesktopSettings(defaultSettings);
    } finally {
      setSettingsLoading(false);
    }
  }

  async function refreshStatus() {
    setChecking(true);
    try {
      setStatus(await invoke<EngineStatus>("engine_status"));
      setBackendAvailable(true);
    } catch {
      setBackendAvailable(false);
    } finally {
      setChecking(false);
    }
  }

  async function applyProxyToTelegram() {
    try {
      await invoke("engine_open_in_telegram");
      setNotice({ kind: "success", text: "Подтверди локальный прокси в Telegram." });
    } catch (error) {
      setNotice({ kind: "error", text: String(error) });
    }
  }

  async function stopEngine() {
    setEngineBusy(true);
    try {
      setStatus(await invoke<EngineStatus>("engine_stop"));
      setNotice({ kind: "info", text: "TGU остановлен." });
    } catch (error) {
      setNotice({ kind: "error", text: String(error) });
    } finally {
      setEngineBusy(false);
    }
  }
  async function startEngine() {
    setEngineBusy(true);
    try {
      setStatus(await invoke<EngineStatus>("engine_start"));
      const telegramLinkOpened = await invoke<boolean>("engine_open_in_telegram_if_needed");
      await refreshStatus();
      setNotice({
        kind: "success",
        text: telegramLinkOpened
          ? "TGU запущен. Подтверди прокси в Telegram."
          : "TGU запущен."
      });
    } catch (error) {
      setNotice({ kind: "error", text: String(error) });
    } finally {
      setEngineBusy(false);
    }
  }

  async function saveDesktopSettings() {
    if (!desktopSettings) return;
    setSettingsSaving(true);
    try {
      const updated = await invoke<DesktopSettings>("settings_save", { settings: desktopSettings });
      setDesktopSettings(updated);
      setNotice({ kind: "success", text: "Настройки сохранены." });
    } catch (error) {
      setNotice({ kind: "error", text: String(error) });
    } finally {
      setSettingsSaving(false);
    }
  }

  async function runDiagnostics() {
    setDiagnosticsRunning(true);
    try {
      const result = await invoke<DiagnosticsSnapshot>("diagnostics_run");
      setDiagnostics(result);
      setNotice({ kind: "success", text: `Диагностика завершена: TLS/HTTP ${result.network_successes}/${result.network_total}, Telegram DC TCP ${result.dc_successes}/${result.dc_total}.` });
    } catch (error) {
      setNotice({ kind: "error", text: String(error) });
    } finally {
      setDiagnosticsRunning(false);
    }
  }

  useEffect(() => {
    void refreshStatus();
    void loadSettings();
    const timer = window.setInterval(() => void refreshStatus(), 2500);
    return () => window.clearInterval(timer);
  }, []);
  const title = nav.find(item => item.id === section)?.label ?? (section === "dpi" ? "DPI" : section === "settings" ? "Настройки" : section === "account" ? "RNMD ID" : "О программе");
  return <div className="desktop-frame">
    <header className="window-titlebar" role="banner">
      <div className="titlebar-drag" data-tauri-drag-region aria-label="Переместить окно TGU Desktop">
        <span className="titlebar-brand" aria-hidden="true"><img src="/tgu-icon.svg" alt=""/></span>
        <span className="titlebar-name" aria-hidden="true">TGU<span className="titlebar-name-secondary">DESKTOP</span></span>
        <span className="titlebar-version" aria-hidden="true">v{appVersion}</span>
      </div>
      <div className="window-controls" role="group" aria-label="Управление окном">
        <button type="button" className="window-control" aria-label="Свернуть окно" title="Свернуть" onClick={() => void getCurrentWindow().minimize().catch(() => setNotice({kind:"error",text:"Не удалось свернуть окно."}))}><Minus size={15}/></button>
        <button type="button" className="window-control" aria-label="Развернуть или восстановить окно" title="Развернуть / восстановить" onClick={() => void getCurrentWindow().toggleMaximize().catch(() => setNotice({kind:"error",text:"Не удалось изменить размер окна."}))}><Square size={13}/></button>
        <button type="button" className="window-control close" aria-label="Свернуть TGU в системный трей" title="Скрыть в трей — TGU продолжит работать" onClick={() => void getCurrentWindow().hide().catch(() => setNotice({kind:"error",text:"Не удалось скрыть TGU в системный трей."}))}><X size={17}/></button>
      </div>
    </header>
    <div className="app-shell">
    <aside className={sidebarExpanded ? "sidebar expanded" : "sidebar collapsed"} aria-label="Навигация TGU">
      <div className="sidebar-head">
        <button className="sidebar-toggle" type="button" onClick={() => setSidebarExpanded(v => !v)}
          aria-label={sidebarExpanded ? "Свернуть боковую панель" : "Развернуть боковую панель"}
          title={sidebarExpanded ? "Свернуть меню" : "Развернуть меню"} aria-expanded={sidebarExpanded}>
          {sidebarExpanded ? <PanelLeftClose size={18}/> : <PanelLeftOpen size={18}/>}
        </button>
      </div>
      <nav className="sidebar-nav-scroll">{nav.map(item => { const Icon = item.icon; return <button key={item.id} type="button"
        title={!sidebarExpanded ? item.label : undefined} aria-label={item.label}
        aria-current={section === item.id ? "page" : undefined}
        className={section === item.id ? "nav-item active" : "nav-item"}
        onClick={() => setSection(item.id)}><Icon className="nav-icon" size={19} strokeWidth={1.8}/><span className="nav-text">{item.label}</span></button>; })}{rnmdAccount?.has_tgu_plus && <button type="button" className={section === "dpi" ? "nav-item active" : "nav-item"} title="DPI" aria-label="DPI" onClick={() => setSection("dpi")}><DpiIcon className="nav-icon" size={19}/><span className="nav-text">DPI</span></button>}</nav>
      <div className="sidebar-bottom">
        <button type="button" title={!sidebarExpanded ? "RNMD ID" : undefined} aria-label="RNMD ID" className={section === "account" ? "nav-item active" : "nav-item"} onClick={() => setSection("account")}>
          <UserRound className="nav-icon" size={19}/><span className="nav-text">{rnmdAccount?.display_name || "RNMD ID"}</span></button>
        <button type="button" title={!sidebarExpanded ? "Настройки" : undefined} aria-label="Настройки" className={section === "settings" ? "nav-item active" : "nav-item"} onClick={() => setSection("settings")}>
          <Settings className="nav-icon" size={19}/><span className="nav-text">Настройки</span></button>
        <button type="button" title={!sidebarExpanded ? "О программе" : undefined} aria-label="О программе" className={section === "about" ? "nav-item active" : "nav-item"} onClick={() => setSection("about")}>
          <CircleHelp className="nav-icon" size={19}/><span className="nav-text">О программе</span></button>
      </div>
    </aside>
    <main className="main">
      <header className="topbar"><div className="breadcrumbs">{title}</div><div className="topbar-right"><button className="icon-button" title="Обновить" onClick={() => void refreshStatus()}><RefreshCw size={17} className={checking ? "spin" : ""}/></button></div></header>
      {notice && <div role={notice.kind === "error" ? "alert" : "status"} className={notice.kind === "error" ? "notice-toast error" : "notice-toast"}><span>{notice.text}</span><button type="button" aria-label="Закрыть сообщение" onClick={() => setNotice(null)}><X size={16}/></button></div>}
      <div className={section === "overview" ? "page home-page" : "page"}>
        {section === "overview" ? <>
          <section className="direct-card">
            <div className="direct-heading">
              <div className="status-main">
                <div className={status.engine_ready ? "direct-symbol on" : "direct-symbol"}><Power size={27}/></div>
                <div><h2>{status.engine_ready ? "TGU включён" : "TGU выключен"}</h2><p>{status.telegram_connected ? "Получен ответ Telegram" : status.engine_ready ? "Ожидаем ответ Telegram" : "Прямое подключение"}</p></div>
              </div>
              <button className={status.engine_ready ? "button secondary" : "button primary"} disabled={engineBusy || !backendAvailable} onClick={() => void (status.engine_ready ? stopEngine() : startEngine())}>{engineBusy ? "…" : status.engine_ready ? "Выключить" : "Включить"}</button>
            </div>
            <dl className="direct-details">
              <div><dt>Маршрут</dt><dd>{status.engine_ready ? status.current_route : "—"}</dd></div>
              <div><dt>Сессии</dt><dd>{status.active_connections}</dd></div>
              <div><dt>Трафик</dt><dd>↑ {formatBytes(status.bytes_up)} · ↓ {formatBytes(status.bytes_down)}</dd></div>
              <div><dt>Время работы</dt><dd>{status.engine_ready ? formatDuration(status.uptime_seconds) : "—"}</dd></div>
            </dl>
            {status.last_error && <div className="proxy-unsupported">{status.last_error}</div>}
            {!backendAvailable && <div className="proxy-unsupported">Движок недоступен.</div>}
            <button className="direct-apply" disabled={!status.engine_ready} onClick={() => void applyProxyToTelegram()}><ExternalLink size={16}/><span>Применить в Telegram</span><ChevronRight size={16}/></button>
          </section>
        </> : section === "dpi" ? <>
          <div className="page-heading">
            <div><div className="eyebrow">RNMD / WINDOWS · TGU+</div><h1>DPI</h1></div>
          </div>
          <section className="direct-card">
            <div className="direct-heading">
              <div className="status-main">
                <div className={reference?.active && (!dpiBusy || dpiWinner) && !dpiStopping ? "direct-symbol on" : "direct-symbol"}><DpiIcon size={29}/></div>
                <div>
                  <h2>{dpiStopping ? "Останавливаем DPI" : dpiBusy && !dpiWinner ? "Подбираем стратегию DPI" : reference?.active ? "DPI включён" : dpiBusy && dpiWinner ? "Переключаем DPI" : "DPI выключен"}</h2>
                  <p>{dpiWinner && dpiBusy ? "Фоновый подбор · " + dpiWinner : dpiBusy && dpiProgress ? "Проверка " + dpiProgress.current + "/" + dpiProgress.total + " · " + dpiProgress.label : reference?.active ? "Стратегия: " + (flowsealProfiles.find(profile => profile.id === reference.strategy)?.label ?? reference.strategy ?? "Flowseal") : "Автоподбор под текущую сеть"}</p>
                </div>
              </div>
              <button className={reference?.active || dpiBusy ? "button secondary" : "button primary"} disabled={dpiStopping || !rnmdAccount?.has_tgu_plus || (!dpiBusy && !reference?.active && (!reference?.available || flowsealProfiles.length === 0))} onClick={() => void toggleDpi()}><DpiIcon size={16}/>{dpiStopping ? "Остановка…" : dpiBusy || reference?.active ? "Выключить" : "Включить"}</button>
            </div>
            {dpiProgress && <div className="panel-footer"><span>{dpiWinner ? "Оптимизация" : "Подбор"} · {dpiProgress.current}/{dpiProgress.total}</span><button type="button" className="button secondary" disabled={dpiStopping} onClick={cancelDpiAuto}>{dpiWinner ? "Оставить текущую" : "Отменить подбор"}</button></div>}
            {dpiSummary && <p role="status">{dpiSummary}</p>}
            {dpiError && <p role="alert">{dpiError}</p>}
            {reference && (!reference.available || flowsealProfiles.length === 0) && <div className="proxy-unsupported">Компонент DPI недоступен. Переустанови TGU Desktop.</div>}
            {reference?.exit_code !== null && reference?.exit_code !== undefined && <p>{reference.message} · Exit {reference.exit_code}</p>}
          </section>
        </> : section === "settings" ? <>
          <div className="page-heading"><h1>Настройки</h1><button className="button primary" disabled={!desktopSettings || settingsSaving} onClick={() => void saveDesktopSettings()}>Сохранить</button></div>
          {settingsLoading || !desktopSettings ? <p>Загрузка…</p> : <section className="panel settings-panel">
            <label className="form-field"><span>Интервал WebSocket ping, сек.</span><input type="number" min={30} max={600} step={15} value={desktopSettings.websocket_ping_interval_seconds} onChange={event => setDesktopSettings({ ...desktopSettings, websocket_ping_interval_seconds: Number(event.target.value) })}/></label>
          </section>}
        </> : section === "diagnostics" ? <>
          <div className="page-heading"><h1>Диагностика</h1><button className="button primary" disabled={diagnosticsRunning} onClick={() => void runDiagnostics()}>{diagnosticsRunning ? "Проверка…" : "Проверить сеть"}</button></div>
          {diagnostics && <>
            <div className="catalog-summary">
              <div><span>TELEGRAM / HTTPS</span><strong>{diagnostics.network_successes} / {diagnostics.network_total}</strong></div>
              <div><span>TELEGRAM DC TCP</span><strong>{diagnostics.dc_successes} / {diagnostics.dc_total}</strong></div>
              <div><span>СОЕДИНЕНИЕ</span><strong>{status.engine_ready ? "TGU running" : "TGU stopped"}</strong></div>
              <div><span>ЗАПУСК ТЕСТА</span><strong>{new Date(diagnostics.generated_at_ms).toLocaleTimeString("ru-RU")}</strong></div>
            </div>
            <section className="panel">
              <div className="panel-heading"><div><h3>Сеть и TLS</h3><p>TCP/443, TLS handshake и HTTP-ответ</p></div></div>
              {diagnostics.network_checks.map(check => <div className="diagnostic-row" key={check.host}><span className={check.tls_http ? "diagnostic-dot success" : check.tcp_443 ? "diagnostic-dot warning" : "diagnostic-dot"}/><div><b>{check.host}</b><small>{check.outcome} · {check.detail}</small></div><strong>{check.elapsed_ms} мс</strong></div>)}
            </section>
            <section className="panel">
              <div className="panel-heading"><div><h3>Telegram DC и access points</h3><p>TCP-подключение к reference IPv4/IPv6 адресам на 80 и 443</p></div></div>
              {diagnostics.dc_checks.map((check, index) => <div className="diagnostic-row" key={`${check.address}-${check.port}-${index}`}><span className={check.reachable ? "diagnostic-dot success" : "diagnostic-dot"}/><div><b>{check.dc_label} · {check.address}:{check.port}</b><small>{check.address_family} · {check.source} · {check.outcome} · {check.detail}</small></div><strong>{check.elapsed_ms} мс</strong></div>)}
              <div className="panel-footer"><span>Список адресов — диагностический reference snapshot; актуальный список DC определяется Telegram.</span></div>
            </section>
          </>}
          {!diagnostics && <div className="empty-state"><div className="empty-icon"><Activity size={20}/></div><b>Диагностика ещё не запускалась</b><span>Проверка покажет, какие домены и DC доступны из текущей сети. Она не меняет системные сетевые настройки.</span><button className="button secondary" disabled={diagnosticsRunning} onClick={() => void runDiagnostics()}>Запустить диагностику</button></div>}
        </> : section === "account" ? <>
          <div className="page-heading"><div><div className="eyebrow">RNMDTEAM / IDENTITY</div><h1>RNMD ID</h1><p>Единая учётная запись TGU для Android и Windows. Вход через Telegram.</p></div>
            <button type="button" className="icon-button" title="Обновить профиль" disabled={rnmdBusy || rnmdLoading} onClick={() => void reloadRnmd()}><RefreshCw size={17} className={rnmdLoading ? "spin" : ""}/></button></div>
          <section className="rnmd-panel">
            {rnmdLoading ? <div className="rnmd-loading"><LoaderCircle size={20} className="spin"/>Загружаю RNMD ID…</div> :
              rnmdAccount ? <>
                <div className="rnmd-profile">
                  <div className="rnmd-avatar">{rnmdAccount.avatar_url ? <img src={rnmdAccount.avatar_url} alt="" referrerPolicy="no-referrer"/> : <UserRound size={30}/>}</div>
                  <div className="rnmd-identity"><span className="eyebrow">ПРОФИЛЬ RNMD ID</span><h2>{rnmdAccount.display_name}</h2><p>{rnmdAccount.telegram_username ? `@${rnmdAccount.telegram_username}` : "Telegram · аккаунт подключён"}</p></div>
                  <span className="state-pill on">{rnmdAccount.has_tgu_plus ? "TGU+" : "TGU FREE"}</span>
                </div>
                <div className="rnmd-info-grid">
                  <div><span>УЧЁТНАЯ ЗАПИСЬ</span><strong>{rnmdAccount.user_id}</strong></div>
                  <div><span>УСТРОЙСТВА</span><strong>{rnmdAccount.devices.length}</strong></div>
                  <div><span>ПОКУПКИ</span><strong>{rnmdAccount.orders.length}</strong></div>
                </div>
                <div className="rnmd-heading"><h3>Подключённые устройства</h3><span>RNMD ID</span></div>
                {rnmdAccount.devices.length ? <div className="rnmd-list">{rnmdAccount.devices.map(d => <div className="rnmd-list-row" key={d.id}><Server size={17}/><div><b>{d.device_name}</b><small>{d.platform} · {d.last_seen_at ? new Date(d.last_seen_at).toLocaleString("ru-RU") : "Нет активности"}</small></div></div>)}</div> : <p className="rnmd-muted">Устройства пока не зарегистрированы.</p>}
                <div className="rnmd-heading"><h3>История покупок</h3><span>{rnmdAccount.orders.length} записей</span></div>
                {rnmdAccount.orders.length ? <div className="rnmd-list">{rnmdAccount.orders.map(o => <div className="rnmd-list-row" key={o.id}><Bookmark size={17}/><div><b>{o.product_code}</b><small>{o.status} · {(o.amount_minor / 100).toLocaleString("ru-RU")} {o.currency}</small></div></div>)}</div> : <p className="rnmd-muted">Покупок пока нет.</p>}
                <div className="rnmd-actions"><button className="button secondary" type="button" disabled={rnmdBusy} onClick={() => void logoutRnmd()}><LogOut size={16}/>{rnmdBusy ? "Выход…" : "Выйти из RNMD ID"}</button></div>
              </> :
              <div className="rnmd-guest">
                <div className="rnmd-guest-icon"><UserRound size={29}/></div><div className="eyebrow">ЕДИНЫЙ АККАУНТ RNMDTEAM</div>
                <h2>Один аккаунт. Все устройства.</h2>
                <p>Войди через Telegram, чтобы открыть профиль RNMD ID, список устройств и покупки. Использовать TGU можно и без входа.</p>
                <button type="button" className="button primary" disabled={rnmdBusy} onClick={() => void loginRnmd()}>{rnmdBusy ? <LoaderCircle className="spin" size={16}/> : <UserRound size={16}/>} {rnmdBusy ? "Ожидаю вход через Telegram…" : "Продолжить с Telegram"}</button>
                <span className="rnmd-muted">Авторизация откроется в системном браузере. Понадобится подтверждение Telegram.</span>
              </div>}
            {rnmdError && <div className="rnmd-error" role="alert">{rnmdError}</div>}
          </section>
        </> : <section className="placeholder-page">
          <div className="eyebrow">TGU DESKTOP</div><h1>{title}</h1>
          <p>TGU Desktop — настольный клиент экосистемы TGU.</p>
          <div className="empty-state"><div className="empty-icon"><CircleHelp size={22}/></div><b>TGU Desktop v{appVersion}</b><span>Локальный прокси Telegram · прямые WSS/TCP.</span></div>
        </section>}
      </div>
    </main>
  </div></div>;
}

export default App;
