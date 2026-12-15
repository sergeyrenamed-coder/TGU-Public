import { useEffect, useState } from "react";
import { DEFAULT_MODEL, NvidiaConsole, NvidiaSettings, type AiView } from "./RnmdAi";
import { MonitorPanel, NetworkPicker, type TrafficPoint, type Report, type ExtendedCheck } from "./MonitorPanel";
import { invoke } from "@tauri-apps/api/core";
import { getVersion } from "@tauri-apps/api/app";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { listen } from "@tauri-apps/api/event";
import { Activity, Bookmark, ChevronRight, CircleHelp, ExternalLink, LayoutDashboard, LoaderCircle, Power, RefreshCw, Server, Settings, X, PanelLeftClose, PanelLeftOpen, UserRound, LogOut, Minus, Square } from "lucide-react";

type Section = "direct-engine" | "overview" | "diagnostics" | "network-monitor" | "settings" | "account" | "about" | "dpi";
type ReferenceProfile = { id: string; label: string; description: string };
type ReferenceStatus = { active: boolean; available: boolean; directory: string; bundle: string; profiles: ReferenceProfile[]; strategy: string | null; message: string; exit_code: number | null; output: string };
type HttpsCheck = { name: string; elapsed_ms: number; http_status: number | null; error: string | null };
type GroupSnapshot = { name:string; connected:number; responses:number; no_response:number; direct:number; micro:number; combined:number; double_split:number; packet_only:number; combined_packet:number; unchanged:number };
type PacketSnapshot = { attempts:number; skipped:number; setup_errors:number; max_payload:number; flows:number; captured:number; split:number; segments:number; passed:number; unsupported:number; errors:number };
type HybridSnapshot = { name:string; trials:{mode:string; started:number; handshake:number; alert:number; other:number; empty:number}[] };
type LabStatus = { hybrid:HybridSnapshot[]; packet:PacketSnapshot; scope:string; groups:GroupSnapshot[]; system_pac: boolean; pac_message: string; active: boolean; mode: number; pac_url: string; proxy_address: string; accepted: number; connected: number; split: number; writes: number; errors: number; message: string; pac_requests: number; denied: number; bytes_up: number; bytes_down: number; responses: number; no_response: number; clean_eof: number; recent: string[] };
type DpiProbe = { platform: string; status: string; windivert_dll_found: boolean; windivert_driver_found: boolean; driver_opened: boolean; resource_directory: string; win32_error: number | null; message: string };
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
type DirectProfile = "control" | "rnmd" | "paced" | "nvidia";
const profileLabels: Record<DirectProfile, string> = {
  nvidia: "NVIDIA · эксперименты",
  paced: "Отправка частями",
  control: "Контрольный прокси",
  rnmd: "Обработка TLS 0.2"
};
type DirectStatus = {
  ai: AiView | null;
  googlevideo_app_bytes_down: number;
  discord_app_bytes_down: number;
  profile: DirectProfile;
  paced: number;
  active: boolean;
  session: number;
  phase: string;
  system_pac: boolean;
  baseline: DiagnosticsSnapshot | null;
  connected: number;
  modified: number;
  responses: number;
  message: string;
  pac_message: string;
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
  extended_checks?: ExtendedCheck[];
  extended_at_ms?: number | null;
  generated_at_ms: number;
  network_checks: NetworkCheck[];
  rnmd_checks?: NetworkCheck[];
  gateway_checks?: NetworkCheck[];
  gateway_checked_at_ms?: number | null;
  rnmd_session?: number;
  rnmd_mode?: DirectProfile | null;
  dc_checks: DcPortCheck[];
  network_successes: number;
  network_total: number;
  dc_successes: number;
  dc_total: number;
};
type MonitorPoint = TrafficPoint & { timestamp: number; telegram: number; youtube: number; discord: number; control: number; dc: number };
type NetworkMonitorView = {
  network: string;
  report: Report;
  history: MonitorPoint[];
  mode: string;
  running: boolean;
  interval_seconds: number;
  targets: string;
  storage_mode: string;
  output_path: string | null;
  cycles: number;
  latest: DiagnosticsSnapshot | null;
  last_error: string | null;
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
  { id: "diagnostics", label: "Диагностика", icon: Activity },
  { id: "network-monitor", label: "Монитор сети", icon: Activity },
  { id: "direct-engine", label: "RNMD Engine", icon: Activity }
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

function compareResult(check?: NetworkCheck) {
  if (!check) return "—";
  if (check.websocket && check.outcome === "gateway_hello") return "Hello · " + check.elapsed_ms + " мс";
  if (check.websocket && check.failed_stage === "websocket") return "WS · " + check.outcome;
  if (check.proxy?.upstream_error === "reset" || (!check.proxy && check.io_error === "reset")) return "TCP Reset";
  if (check.http_status) return "HTTP " + check.http_status + " · " + check.elapsed_ms + " мс";
  return [check.failed_stage?.toUpperCase(), check.outcome].filter(Boolean).join(" · ");
}

function probeTime(ms: number | null) {
  return ms == null ? "—" : ms + " мс";
}

function ConnectionDetails({ label, check }: {label: string; check: NetworkCheck}) {
  const proxy = check.proxy;
  const tcp = check.tcp_info.latest;
  const upstreamError = proxy ? proxy.upstream_error : check.io_error;
  const errorCode = proxy ? proxy.upstream_os_error : check.os_error;
  return <div className="probe-details">
    <b>{label}</b>
    <div>{check.remote_address ?? "IP не определён"} · {check.adapter_name ?? "адаптер неизвестен"}</div>
    <div>DNS {probeTime(check.dns_ms)} · TCP {probeTime(check.tcp_ms)}</div>
    {proxy && <div>CONNECT целиком {probeTime(check.connect_ms)} · попыток TCP {proxy.attempts.length}</div>}
    <div>TLS {probeTime(check.tls_ms)} · HTTP {probeTime(check.http_ms)}</div>
    {check.tls_version && <div>{check.tls_version} · {check.cipher}{(check.tls_ms ?? 0) > 3000 && " · позже 3 с"}</div>}
    {tcp && <>
      <div>RTT {(tcp.rtt_us / 1000).toFixed(1)} мс · MSS {tcp.mss} Б</div>
      <div>TCP ↑ {tcp.bytes_out} Б · ↓ {tcp.bytes_in} Б · в пути {tcp.in_flight} Б</div>
      <div>Повторно {tcp.retrans_bytes} Б · таймаутов TCP {tcp.timeout_episodes} · дублей ACK {tcp.dup_acks}</div>
      <div>Возраст соединения при замере · {tcp.age_ms} мс</div>
    </>}
    {check.tcp_info.error && <div>{tcp ? "Последний замер не удался" : "Нет данных TCP"} · {check.tcp_info.error}</div>}
    {upstreamError && <div>Ошибка соединения · {upstreamError} {errorCode ?? ""}</div>}
    {proxy?.upstream_eof && <div>Сервер завершил передачу (EOF)</div>}
    {proxy?.first_record_type && <div>Первый ответ TLS · {proxy.first_record_type}</div>}
    {proxy && proxy.stage && <>
      <div>К серверу {proxy.bytes_up} Б · от сервера {proxy.bytes_down} Б</div>
      <div>Первый ответ после CONNECT · {probeTime(proxy.first_reply_ms)}</div>
      {proxy.paced_writes > 0 && <div>Записей в сокет · {proxy.paced_writes} · {probeTime(proxy.paced_ms)}</div>}
      <div>Изменений ClientHello · {proxy.modified ? 1 : 0}</div>
    </>}
    <div>{check.classification}</div>
    {check.failed_stage && <div>{check.detail}</div>}
    {proxy?.error && proxy.error !== check.detail && <div>{proxy.error}</div>}
  </div>;
}

function RouteComparison({ snapshot }: { snapshot: DiagnosticsSnapshot }) {
  if (!snapshot.rnmd_checks?.length) return null;
  const route = profileLabels[snapshot.rnmd_mode ?? "rnmd"];
  const checks = snapshot.rnmd_checks;
  const pairs = checks.map(check => ({
    check, plain: snapshot.network_checks.find(item => item.host === check.host)
  }));
  const directReplies = pairs.filter(pair => pair.plain?.tls_http).length;
  const proxyReplies = checks.filter(check => check.tls_http).length;
  const onlyDirect = pairs.filter(({plain, check}) => plain?.tls_http && !check.tls_http).length;
  const onlyProxy = pairs.filter(({plain, check}) => plain && !plain.tls_http && check.tls_http).length;
  const different = pairs.filter(({plain, check}) => plain?.remote_address && check.remote_address && plain.remote_address !== check.remote_address).length;
  return <section className="panel settings-panel">
    <div className="panel-heading">
      <div><h3>YouTube и Discord</h3><p>Ответы HTTPS · {new Date(snapshot.generated_at_ms).toLocaleTimeString("ru-RU")} · Нажми на домен для подробностей</p></div>
    </div>
    <p>Ответ только напрямую · {onlyDirect} / только через прокси · {onlyProxy} / разные IP · {different}</p>
    <p>Любой HTTP-код подтверждает получение ответа. Для проверки воспроизведения запусти видео в браузере.</p>
    {snapshot.gateway_checks?.length === 2 && <details className="probe-row">
      <summary className="probe-grid">
        <span>Discord WebSocket · {new Date(snapshot.gateway_checked_at_ms ?? snapshot.generated_at_ms).toLocaleTimeString("ru-RU")}</span>
        <span>{compareResult(snapshot.gateway_checks[0])}</span>
        <strong>{compareResult(snapshot.gateway_checks[1])}</strong>
      </summary>
      <div className="probe-pair">
        <ConnectionDetails label="Напрямую" check={snapshot.gateway_checks[0]}/>
        <ConnectionDetails label={route} check={snapshot.gateway_checks[1]}/>
      </div>
    </details>}
    <div className="probe-grid probe-head">
      <span>Домен</span><span>Напрямую · {directReplies}/{checks.length}</span>
      <span>{route} · {proxyReplies}/{checks.length}</span>
    </div>
    {pairs.map(({check, plain}) => <details className="probe-row" key={check.host}>
      <summary className="probe-grid">
        <span>{check.host}</span><span>{compareResult(plain)}</span><strong>{compareResult(check)}</strong>
      </summary>
      <div className="probe-pair">
        {plain && <ConnectionDetails label="Напрямую" check={plain}/>}
        <ConnectionDetails label={route} check={check}/>
      </div>
      {plain?.remote_address && check.remote_address && plain.remote_address !== check.remote_address &&
        <p>Соединения попали на разные IP-адреса.</p>}
    </details>)}
    <p>Код HTTP подтверждает ответ сервера. Видео и голосовую связь проверяй в приложениях.</p>
  </section>;
}

function App() {
  const [direct, setDirect] = useState<DirectStatus | null>(null);
  const [networkLabel, setNetworkLabel] = useState("Без метки");
  const [routeWindows, setRouteWindows] = useState(false);
  const [profile, setProfile] = useState<DirectProfile>("paced");
  const [aiModel, setAiModel] = useState(DEFAULT_MODEL);
  const [aiConsent, setAiConsent] = useState(false);
  const [directBusy, setDirectBusy] = useState(false);
  const [directError, setDirectError] = useState("");
  async function directCommand(command: "start" | "stop" | "baseline") {
    setDirectBusy(true);
    setDirectError("");
    try {
      const status = await invoke<DirectStatus>("direct_engine_" + command,
        command === "start" ? { systemPac: profile !== "nvidia" && routeWindows, profile,
          nvidiaOptIn: profile === "nvidia" && aiConsent,
          nvidiaModel: profile === "nvidia" ? aiModel.trim() : null } : undefined);
      setDirect(status);
      if (command === "start" && status.active) {
        setAiConsent(false);
        setSection("network-monitor");
        try {
          setNetworkMonitor(await invoke<NetworkMonitorView>("network_monitor_start", { network: networkLabel }));
        } catch (error) {
          if (profile === "nvidia") {
            setDirect(await invoke<DirectStatus>("direct_engine_stop"));
            setSection("direct-engine");
          }
          throw error;
        }
      }
    } catch (error) {
      setDirectError(String(error));
    } finally {
      setDirectBusy(false);
    }
  }
  const [section, setSection] = useState<Section>("overview");
  const [sidebarExpanded, setSidebarExpanded] = useState(false);
  const [appVersion, setAppVersion] = useState("0.4.5");
  const [rnmdAccount, setRnmdAccount] = useState<RnmdAccount | null>(null);
  const [rnmdBusy, setRnmdBusy] = useState(false);
  const [dpiProbe, setDpiProbe] = useState<DpiProbe | null>(null);
  const [dpiBusy, setDpiBusy] = useState(false);
  const [lab, setLab] = useState<LabStatus | null>(null);
  const [strategy, setStrategy] = useState(128);
  const [microScope,setMicroScope] = useState("youtube");
  const [useSystemPac, setUseSystemPac] = useState(false);
  const [pacRecovery, setPacRecovery] = useState("");
  useEffect(() => {
    if(section==="dpi") void invoke<string>("dpi_pac_recovery").then(setPacRecovery).catch(()=>{});
  },[section]);
  const [labBusy, setLabBusy] = useState(false);
  const [labError, setLabError] = useState<string | null>(null);
  const [reference, setReference] = useState<ReferenceStatus | null>(null);
  const [refStrategy, setRefStrategy] = useState("multisplit");
  const [refBusy, setRefBusy] = useState(false);
  const [refError, setRefError] = useState<string | null>(null);
  const [refChecks, setRefChecks] = useState<HttpsCheck[]>([]);
  const [refCheckLabel, setRefCheckLabel] = useState("");
  useEffect(() => {
    if (section !== "dpi") return;
    let live=true;
    const poll=async()=>{try{const s=await invoke<ReferenceStatus>("dpi_reference_status");if(live)setReference(s);}catch{}};
    void poll();
    const timer=window.setInterval(()=>void poll(),1500);
    return()=>{live=false;window.clearInterval(timer);};
  },[section]);
  async function toggleReference() {
    setRefBusy(true);setRefError(null);setRefChecks([]);setRefCheckLabel("");
    try{setReference(await (reference?.active ? invoke<ReferenceStatus>("dpi_reference_stop") : invoke<ReferenceStatus>("dpi_reference_start",{strategy:refStrategy})));}
    catch(e){setRefError(String(e));}finally{setRefBusy(false);}
  }
  async function checkReference() {
    setRefBusy(true);setRefError(null);setRefChecks([]);
    setRefCheckLabel(reference?.active ? reference.strategy || "WinDivert" : "Direct");
    try{setRefChecks(await invoke<HttpsCheck[]>("dpi_reference_check"));}
    catch(e){setRefError(String(e));}finally{setRefBusy(false);}
  }
  useEffect(() => {
    if (section !== "dpi") return;
    let live = true;
    const poll = async () => { try { const s = await invoke<LabStatus>("dpi_lab_status"); if (live) setLab(s); } catch {} };
    void poll();
    const timer = window.setInterval(() => void poll(), 1500);
    return () => { live = false; window.clearInterval(timer); };
  }, [section]);
  async function toggleLab() {
    setLabBusy(true); setLabError(null);
    try { setLab(await (lab?.active ? invoke<LabStatus>("dpi_lab_stop") : invoke<LabStatus>("dpi_lab_start", { strategy, systemPac: useSystemPac, scope: microScope }))); }
    catch (error) { setLabError(String(error)); }
    finally { setLabBusy(false); }
  }
  const [dpiError, setDpiError] = useState<string | null>(null);
  async function runDpiProbe() {
    setDpiBusy(true); setDpiError(null); setDpiProbe(null);
    try { setDpiProbe(await invoke<DpiProbe>("dpi_probe")); }
    catch (error) { setDpiError(String(error)); }
    finally { setDpiBusy(false); }
  }
  useEffect(() => {
    if (!rnmdAccount?.has_tgu_plus) {
      setDpiProbe(null);
      setDpiError(null);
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
  const [networkMonitor, setNetworkMonitor] = useState<NetworkMonitorView | null>(null);
  const [networkMonitorBusy, setNetworkMonitorBusy] = useState(false);
  useEffect(() => {
    if (directBusy || !["direct-engine", "network-monitor", "dpi"].includes(section)) return;
    let live = true;
    const poll = async () => {
      try {
        const status = await invoke<DirectStatus>("direct_engine_status");
        if (live) setDirect(status);
      } catch (error) {
        if (live) setDirectError(String(error));
      }
    };
    void poll();
    const timer = window.setInterval(poll, 2500);
    return () => { live = false; window.clearInterval(timer); };
  }, [section, directBusy]);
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

  async function refreshNetworkMonitor() {
    try {
      setNetworkMonitor(await invoke<NetworkMonitorView>("network_monitor_status"));
    } catch (error) {
      setNotice({ kind: "error", text: `Не удалось получить состояние Network Monitor: ${String(error)}` });
    }
  }

  async function startNetworkMonitor() {
    setNetworkMonitorBusy(true);
    try {
      setNetworkMonitor(await invoke<NetworkMonitorView>("network_monitor_start", { network: networkLabel }));
      setNotice({ kind: "success", text: "RNMD Network Monitor запущен. Проверка всех целей выполняется каждые 10 секунд." });
    } catch (error) {
      setNotice({ kind: "error", text: `Не удалось запустить Network Monitor: ${String(error)}` });
    } finally {
      setNetworkMonitorBusy(false);
    }
  }

  async function stopNetworkMonitor() {
    setNetworkMonitorBusy(true);
    try {
      setNetworkMonitor(await invoke<NetworkMonitorView>("network_monitor_stop"));
      setNotice({ kind: "info", text: "RNMD Network Monitor остановлен." });
    } catch (error) {
      setNotice({ kind: "error", text: `Не удалось остановить Network Monitor: ${String(error)}` });
    } finally {
      setNetworkMonitorBusy(false);
    }
  }

  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | undefined;
    void invoke<NetworkMonitorView>("network_monitor_status").then(value => {
      if (!disposed) setNetworkMonitor(value);
    }).catch(() => {});
    void listen<NetworkMonitorView>("network-monitor-update", event => {
      setNetworkMonitor(event.payload);
    }).then(stop => {
      if (disposed) stop();
      else unlisten = stop;
    });
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, []);

  useEffect(() => {
    void refreshStatus();
    void loadSettings();
    const timer = window.setInterval(() => void refreshStatus(), 2500);
    return () => window.clearInterval(timer);
  }, []);
  const title = nav.find(item => item.id === section)?.label ?? (section === "dpi" ? "DPI Lab" : section === "settings" ? "Настройки" : section === "account" ? "RNMD ID" : "О программе");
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
        onClick={() => setSection(item.id)}><Icon className="nav-icon" size={19} strokeWidth={1.8}/><span className="nav-text">{item.label}</span></button>; })}{rnmdAccount?.has_tgu_plus && <button type="button" className={section === "dpi" ? "nav-item active" : "nav-item"} title="DPI Lab" aria-label="DPI Lab" onClick={() => setSection("dpi")}><Activity className="nav-icon" size={19}/><span className="nav-text">DPI Lab</span></button>}</nav>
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
          <div className="page-heading"><div><div className="eyebrow">RNMD / WINDOWS DPI LAB · TGU+</div><h1>DPI Lab</h1><p>Этап 3 — сравнение локального Rust-прокси и эталонного пакетного движка.</p></div></div>
          <section className="direct-card">
            <div className="direct-heading"><div className="status-main"><div className={dpiProbe?.driver_opened ? "direct-symbol on" : "direct-symbol"}><Activity size={27}/></div><div><h2>{dpiProbe?.driver_opened ? "Драйвер доступен" : "Проверка драйвера"}</h2><p>Windows x64 · WinDivert</p></div></div>
            <button type="button" className="button primary" disabled={dpiBusy || !rnmdAccount?.has_tgu_plus} onClick={() => void runDpiProbe()}>{dpiBusy ? "Проверка…" : "Проверить"}</button></div>
            {dpiProbe && <><dl className="direct-details"><div><dt>WinDivert.dll</dt><dd>{dpiProbe.windivert_dll_found ? "OK" : "Нет"}</dd></div><div><dt>WinDivert64.sys</dt><dd>{dpiProbe.windivert_driver_found ? "OK" : "Нет"}</dd></div><div><dt>Open / Close</dt><dd>{dpiProbe.driver_opened ? "OK" : "FAIL"}</dd></div><div><dt>Win32 error</dt><dd>{dpiProbe.win32_error ?? "—"}</dd></div></dl><p>{dpiProbe.message}</p><small>{dpiProbe.resource_directory}</small></>}
            {dpiError && <p role="alert">{dpiError}</p>}
            <p>Проверка WinDivert не меняет трафик. Telegram Direct работает отдельно.</p>
          </section>
          <section className="panel settings-panel">
            <div className="panel-heading"><div><h3>TLS Lab — локальный прокси</h3><p>{lab?.active ? "Запущен" : "Выключен"} · только выбранные домены через PAC</p></div><button className="button primary" disabled={labBusy || refBusy || reference?.active || !rnmdAccount?.has_tgu_plus} onClick={() => void toggleLab()}>{labBusy ? "…" : lab?.active ? "Выключить" : "Включить"}</button></div>
            <label className="form-field"><span>Стратегия TLS</span><select disabled={lab?.active || labBusy} value={lab?.active ? lab.mode : strategy} onChange={e => setStrategy(Number(e.target.value))}>{lab?.mode === 300 && <option value={300}>RNMD Direct</option>}{lab?.mode === 301 && <option value={301}>RNMD · контроль</option>}{lab?.mode === 302 && <option value={302}>RNMD · отправка частями</option>}{lab?.mode === 303 && <option value={303}>RNMD · NVIDIA</option>}<option value={0}>Direct (контроль)</option>{[2,4,8,16,32,64,128,256,512,1024].map(n => <option key={n} value={n}>TLS Micro {n} B</option>)}<option value={104}>Combined SNI · все целевые домены</option><option value={200}>RNMD DoubleSplit · TLS 128 / TCP 64 B</option><option value={201}>RNMD TCP Only · неизменённый TLS</option><option value={202}>RNMD Hybrid Engine · авто-сравнение</option></select></label>
            {[200,201,202].includes(lab?.active ? lab.mode : strategy) && <p>Эксперимент WinDivert: запусти TGU от имени администратора. Перехват только начальных данных собственных соединений прокси. Zapret не нужен.</p>}
            <label className="form-field"><span>Область TLS / Hybrid</span><select disabled={lab?.active || labBusy || strategy===0 || strategy===104} value={lab?.active ? lab.scope : microScope} onChange={e=>setMicroScope(e.target.value)}><option value="youtube">Весь YouTube (включая GoogleVideo)</option><option value="media">Только GoogleVideo</option><option value="discord">Только Discord</option><option value="all">YouTube + Discord</option><option value="legacy">Старый режим: GoogleVideo Micro, остальные Combined</option></select></label>
            <p>В новых областях остальные целевые домены идут без фрагментации. example.com всегда Direct. Режимы Direct и Combined не зависят от области Micro.</p>
            <label className="form-field"><span><input type="checkbox" checked={lab?.active ? lab.system_pac : useSystemPac} disabled={lab?.active || labBusy} onChange={e=>setUseSystemPac(e.target.checked)}/> Подключать системный PAC Windows</span></label>
            <p>{lab?.active ? lab.system_pac ? "Системный PAC: включён. Открой обычный браузер." : "Режим отдельного браузера." : "Системный PAC необязателен. Перед включением отключи INCY/Happ и другие системные прокси."}</p>
            {lab?.pac_message && <p>{lab.pac_message}</p>}
            {pacRecovery && <small>{pacRecovery}</small>}
            <p>Без системного PAC: отдельный тестовый профиль, PAC URL <code>http://127.0.0.1:18439/proxy.pac</code>. Команда запуска — в WINDOWS_DPI_LAB.md.</p>
            <p>Контроль: открой https://example.com в тестовом браузере. Он проходит через тот же прокси, но без TLS-фрагментации. Затем проверь YouTube и Discord Web.</p>
            <p>Системный PAC действует только для приложений, которые его поддерживают. UDP и нативный Discord пока не подтверждены. Остальные сайты DIRECT.</p>
            {lab && <><dl className="direct-details"><div><dt>CONNECT</dt><dd>{lab.accepted}</dd></div><div><dt>Upstream</dt><dd>{lab.connected}</dd></div><div><dt>TLS split</dt><dd>{lab.split}</dd></div><div><dt>Записей в сокет</dt><dd>{lab.writes}</dd></div><div><dt>Ошибки</dt><dd>{lab.errors}</dd></div><div><dt>PAC запросы / отказано</dt><dd>{lab.pac_requests} / {lab.denied}</dd></div><div><dt>Ответ сервера / без ответа</dt><dd>{lab.responses} / {lab.no_response}</dd></div><div><dt>Чистый EOF</dt><dd>{lab.clean_eof}</dd></div>{[200,201,202].includes(lab.mode) && <><div><dt>WinDivert: попытки / пропуск / ошибка</dt><dd>{lab.packet.attempts} / {lab.packet.skipped} / {lab.packet.setup_errors}</dd></div><div><dt>Макс. TCP payload</dt><dd>{lab.packet.max_payload} B</dd></div><div><dt>WinDivert / потоки</dt><dd>{lab.packet.flows}</dd></div><div><dt>Перехвачено / разделено</dt><dd>{lab.packet.captured} / {lab.packet.split}</dd></div><div><dt>Отправлено частей</dt><dd>{lab.packet.segments}</dd></div><div><dt>Без изменения / неподдерж.</dt><dd>{lab.packet.passed} / {lab.packet.unsupported}</dd></div><div><dt>Ошибки WinDivert</dt><dd>{lab.packet.errors}</dd></div></>}<div><dt>Трафик ↑ / ↓</dt><dd>{formatBytes(lab.bytes_up)} / {formatBytes(lab.bytes_down)}</dd></div></dl><p>{lab.message}</p><div className="panel-heading"><div><h3>Ответы по группам</h3><p>Доля ответов среди завершившихся ожиданий первого ответа; не подтверждает TLS или воспроизведение.</p></div></div>{lab.groups.map(g=>{const resolved=g.responses+g.no_response;return <div className="diagnostic-row" key={g.name}><div><b>{g.name}</b><small>Micro {g.micro} · DoubleSplit {g.double_split} · TCP {g.packet_only} · Combined+TCP {g.combined_packet} · Combined {g.combined} · Direct {g.direct} · без изменения {g.unchanged}</small><small>Ответ {g.responses} · без ответа {g.no_response} · ожидают {Math.max(0,g.connected-resolved)}</small></div><strong>{resolved?Math.round(g.responses/resolved*100)+"%":"—"}</strong></div>})}{lab.mode===202 && <><h3>Hybrid · сравнение профилей</h3><p>Обучение только по первому ответу. Результат не доказывает полноценный HTTPS/видео. При новой сессии счётчики сбрасываются.</p>{lab.hybrid.filter(g=>g.trials.some(t=>t.started>0)).map(g=><div key={g.name}><b>{g.name}</b>{g.trials.map(t=><div className="diagnostic-row" key={t.mode}><span>{t.mode}</span><div><small>Handshake {t.handshake} · Alert {t.alert} · Другой {t.other} · Без ответа {t.empty}</small><small>Попытки {t.started}</small></div></div>)}</div>)}</>}<details open><summary>Последние события ({lab.recent.length})</summary><pre style={{whiteSpace:"pre-wrap",overflowWrap:"anywhere",fontSize:"12px",lineHeight:"1.6"}}>{lab.recent.join("\n")}</pre><button type="button" className="button secondary" onClick={() => void navigator.clipboard.writeText(lab.recent.join("\n")).catch(() => setLabError("Не удалось скопировать журнал."))}>Копировать журнал</button></details></>}
            {labError && <p role="alert">{labError}</p>}
          </section>
          <section className="panel settings-panel">
            <div className="panel-heading"><div><h3>Packet Lab · Zapret 2</h3><p>{refStrategy.startsWith("flowseal-")
                ? "Профили Flowseal используют системный WinDivert для TCP и UDP. Могут затронуть другие приложения. Игровой фильтр отключён."
                : "Профили TGU · только TLS/443 и целевые домены."}</p></div><button className="button primary" disabled={!reference || (!reference.active && !reference.available) || refBusy || labBusy || lab?.active || !rnmdAccount?.has_tgu_plus} onClick={() => void toggleReference()}>{refBusy ? "…" : reference?.active ? "Остановить" : "Запустить"}</button></div>
            <label className="form-field"><span>Пакетная стратегия</span><select disabled={reference?.active || refBusy} value={refStrategy} onChange={e=>setRefStrategy(e.target.value)}>{reference?.profiles.map(p=><option key={p.id} value={p.id}>{p.id.startsWith("flowseal-") ? "Flowseal · " + p.label : p.label + " · " + p.description}</option>)}</select></label>
            <p>{reference?.available
              ? "Пакет найден. Перед запуском TGU проверит файлы. Нужны права администратора."
              : "Установи или восстанови компонент Flowseal через установщик TGU Desktop."}</p>
            {reference && <><small>{reference.directory}</small><p>{reference.message}{reference.exit_code !== null ? " · Exit "+reference.exit_code : ""}</p>{reference.output && <details><summary>Вывод winws2 (последние 4 KiB)</summary><pre style={{whiteSpace:"pre-wrap",overflowWrap:"anywhere"}}>{reference.output}</pre></details>}</>}
            <button type="button" className="button secondary" disabled={refBusy || labBusy || lab?.active || !rnmdAccount?.has_tgu_plus} onClick={()=>void checkReference()}>HTTPS-тест (Direct / текущий профиль)</button>
            {refChecks.length>0 && <><p>Профиль: {refCheckLabel}</p>{refChecks.map(q=><div className="diagnostic-row" key={q.name}><span>{q.name}</span><div><b>{q.http_status===null?"Ошибка":"HTTP "+q.http_status}</b><small>{q.error || "Ответ получен"}</small></div><strong>{q.elapsed_ms} мс</strong></div>)}</>}
            <p>Проверяй обычный браузер без PAC. HTTP-ответ не подтверждает воспроизведение видео. Запуск требует прав администратора; не отключай защиту Windows.</p>
            {refError && <pre role="alert" style={{whiteSpace:"pre-wrap"}}>{refError}</pre>}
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
        </> : section === "direct-engine" ? <>
          <div className="page-heading">
            <div><div className="eyebrow">TGU+ / WINDOWS</div><h1>RNMD Direct 0.9.0</h1>
              <p>YouTube и Discord · HTTPS и WebSocket через локальный прокси</p></div>
          </div>
          <section className="panel settings-panel">
            <div className="panel-heading">
              <h3>{direct?.active ? "Движок запущен" : "Подключение"}</h3>
              <button className="button primary"
                disabled={directBusy || !direct || (!direct.active && (!rnmdAccount?.has_tgu_plus || (profile === "nvidia" && !aiConsent)))}
                onClick={() => void directCommand(direct?.active ? "stop" : "start")}>
                <Power size={14}/>{directBusy ? "Подожди…" : direct?.active ? "Остановить RNMD" : "Запустить и проверить"}
              </button>
            </div>
            {!rnmdAccount?.has_tgu_plus && !direct?.active && <p>Для запуска войди в RNMD ID с активным TGU+.</p>}
            <NetworkPicker locked={!!networkMonitor?.running || directBusy || networkMonitorBusy}
              value={networkMonitor?.running ? networkMonitor.network : networkLabel} change={setNetworkLabel}/>
            <label className="form-field">
              <span>Режим локального прокси</span>
              <select disabled={directBusy || direct?.active}
                value={direct?.active ? direct.profile : profile}
                onChange={event => { setProfile(event.target.value as DirectProfile); setAiConsent(false); }}>
                <option value="nvidia">NVIDIA · экспериментальный режим</option>
                <option value="paced">Отправка частями · пауза 10 мс</option>
                <option value="control">Контроль · HTTPS без изменения TLS</option>
                <option value="rnmd">RNMD · обработка ClientHello из версии 0.2</option>
              </select>
            </label>
            {!direct?.active && profile === "nvidia" && <NvidiaSettings locked={directBusy} model={aiModel}
              setModel={setAiModel} consent={aiConsent} setConsent={setAiConsent}/>}
            {(direct?.active ? direct.profile : profile) === "paced" &&
              <p>Прокси передаёт начало TLS-соединения за несколько записей в сокет, сохраняя исходные байты. Дальше данные идут без добавленных пауз.</p>}
            <p>Монитор сравнит два маршрута для девяти доменов каждые 10 секунд. На TLS отводится 6 секунд. При запуске и примерно раз в минуту проверяются IPv4, IPv6, загрузка двух изображений и Discord WebSocket без авторизации.</p>
            {(direct?.active ? direct.profile : profile) === "nvidia"
              ? <p>Проверки выполняет только монитор. Системный прокси Windows и трафик приложений остаются без изменений.</p>
              : <><label><input type="checkbox" checked={direct?.active ? direct.system_pac : routeWindows}
              disabled={directBusy || direct?.active} onChange={event => setRouteWindows(event.target.checked)}/> Подключить приложения через системный PAC Windows</label>
            <p>При включении TGU временно задаст сценарий прокси для выбранных доменов. После остановки восстановит настройки. Отключи галочку для проверки только в мониторе.</p>
            <p>После запуска заново открой браузер и Discord. Голосовой UDP и QUIC работают вне этого режима.</p></>}
            {direct?.message && <p>{direct.message} {direct.pac_message}</p>}
            {directError && <p role="alert">{directError}</p>}
            {direct && direct.session > 0 && <dl className="direct-details">
              <div><dt>Соединения</dt><dd>{direct.connected}</dd></div>
              {direct.profile === "paced" || direct.profile === "nvidia"
                ? <div><dt>Обработано записей TLS</dt><dd>{direct.paced}</dd></div>
                : <div><dt>Изменённые ClientHello</dt><dd>{direct.modified}</dd></div>}
              <div><dt>Ответы сервера</dt><dd>{direct.responses}</dd></div>
            </dl>}
            <div className="monitor-actions">
              <button className="button secondary" disabled={directBusy || direct?.active} onClick={() => void directCommand("baseline")}>Базовая диагностика</button>
              <button className="button secondary" onClick={() => setSection("network-monitor")}>Открыть монитор</button>
            </div>
            {direct?.baseline && <p>Базовый замер · HTTPS {direct.baseline.network_successes}/{direct.baseline.network_total} · DC {direct.baseline.dc_successes}/{direct.baseline.dc_total}</p>}
          </section>
          {direct?.ai && direct.active && <NvidiaConsole key={direct.session} session={direct.session} ai={direct.ai} active={true} running={!!networkMonitor?.running}/>}
        </> : section === "network-monitor" ? <>
          <div className="page-heading">
            <div><div className="eyebrow">RNMD / NETWORK OBSERVABILITY</div><h1>Network Monitor 0.9</h1><p>Проверка Telegram, YouTube, Discord и контрольных целей.</p></div>
            <div className="monitor-actions">
              <button className="button secondary" disabled={networkMonitorBusy} onClick={() => void refreshNetworkMonitor()}><RefreshCw size={14}/>Обновить</button>
              {networkMonitor?.running
                ? <button className="button primary" disabled={networkMonitorBusy} onClick={() => void stopNetworkMonitor()}><Power size={14}/>Остановить</button>
                : <button className="button primary" disabled={networkMonitorBusy} onClick={() => void startNetworkMonitor()}>{networkMonitorBusy ? "Запуск…" : "Запустить мониторинг"}</button>}
            </div>
          </div>
          <div className="catalog-summary">
            <div><span>СОСТОЯНИЕ</span><strong>{networkMonitor?.running ? "RUNNING" : "STOPPED"}</strong></div>
            <div><span>ИНТЕРВАЛ</span><strong>10 секунд</strong></div>
            <div><span>ЦЕЛИ</span><strong>ALL</strong></div>
            <div><span>ЦИКЛЫ</span><strong>{networkMonitor?.cycles ?? 0}</strong></div>
          </div>
          <section className="panel settings-panel">
            <div className="panel-heading"><div><h3>Сеть и отчёт</h3><p>network-monitor-report.txt и network-monitor-summary.json обновляются после каждого замера. В журнале JSONL есть IP-адреса и имена адаптеров.</p></div><span className={networkMonitor?.running ? "state-pill on" : "state-pill"}>{networkMonitor?.running ? "LIVE" : "IDLE"}</span></div>
            <NetworkPicker locked={!!networkMonitor?.running || directBusy || networkMonitorBusy}
              value={networkMonitor?.running ? networkMonitor.network : networkLabel} change={setNetworkLabel}/>
            <p>Режим на момент проверки: {networkMonitor?.mode || "—"}</p>
            <div className="monitor-export-path">{networkMonitor?.output_path ?? "Путь появится после первого запуска"}</div>
            <div className="panel-footer"><span>Хранение: local_export · Файл: network-monitor.jsonl · Ротация при 10 МБ</span><span>{networkMonitor?.latest ? new Date(networkMonitor.latest.generated_at_ms).toLocaleTimeString("ru-RU") : "Ожидание первого цикла"}</span></div>
          </section>
          {direct?.ai && <NvidiaConsole key={direct.session} session={direct.session} ai={direct.ai} active={direct.active} running={!!networkMonitor?.running}/>}
          {direct?.active && <section className="panel settings-panel">
            <div className="panel-heading"><div><h3>{profileLabels[direct.profile]} · {direct.system_pac ? "Windows PAC" : "только проверка"}</h3>
              <p>{direct.profile === "paced" || direct.profile === "nvidia"
                ? "Обработано записей TLS · " + direct.paced
                : "Изменено ClientHello за сеанс · " + direct.modified}</p></div>
              <button className="button secondary" disabled={directBusy} onClick={() => void directCommand("stop")}>Остановить RNMD</button>
            </div>
            {directError && <p role="alert">{directError}</p>}
            <p>Данные приложений через RNMD за сеанс · Google Video {(direct.googlevideo_app_bytes_down / 1048576).toFixed(2)} МБ · Discord {(direct.discord_app_bytes_down / 1024).toFixed(1)} КБ</p>
            <p>Проверки монитора исключены. Счётчики учитывают только трафик через этот прокси.</p>
            {networkMonitor?.running && networkMonitor.latest?.rnmd_session !== direct.session && <p>Идёт первый парный замер…</p>}
          </section>}
          {networkMonitor && <MonitorPanel report={networkMonitor.report} history={networkMonitor.history}
            extra={networkMonitor.latest?.extended_checks} at={networkMonitor.latest?.extended_at_ms}/>}
          {networkMonitor?.latest && (!direct?.active || networkMonitor.latest.rnmd_session === direct.session) &&
            <RouteComparison key={networkMonitor.latest.rnmd_session} snapshot={networkMonitor.latest}/>}
          {networkMonitor?.last_error && <section className="panel monitor-error"><div className="diagnostic-row"><span className="diagnostic-dot"/><div><b>Ошибка мониторинга</b><small>{networkMonitor.last_error}</small></div></div></section>}
          {networkMonitor && networkMonitor.history?.length > 0 && <section className="panel" style={{paddingBottom:16,marginBottom:14}}>
            <div className="panel-heading"><div><h3>Прямые проверки · история доступности</h3><p>Последние 120 циклов · доля ответивших целей</p></div></div>
            {([{key:"telegram",label:"Telegram",max:4},{key:"youtube",label:"YouTube",max:5},{key:"discord",label:"Discord",max:4},{key:"control",label:"Контроль",max:2},{key:"dc",label:"Telegram DC",max:26}] as const).map(group => <div key={group.key} style={{marginBottom:12}}><small>{group.label}</small><svg viewBox="0 0 360 44" width="100%" height="44" preserveAspectRatio="none" role="img" aria-label={group.label}><path d="M0 43 H360 M0 1 H360" stroke="#333" fill="none"/><polyline fill="none" stroke="#ddd" strokeWidth="1.5" points={networkMonitor.history.map((p,i)=>`${i*360/Math.max(1,networkMonitor.history.length-1)},${43-42*p[group.key]/group.max}`).join(" ")}/></svg></div>)}
          </section>}
          {networkMonitor?.latest ? <>
            <div className="catalog-summary">
              <div><span>HTTPS / TLS</span><strong>{networkMonitor.latest.network_successes} / {networkMonitor.latest.network_total}</strong></div>
              <div><span>TELEGRAM DC TCP</span><strong>{networkMonitor.latest.dc_successes} / {networkMonitor.latest.dc_total}</strong></div>
              <div><span>ПОСЛЕДНИЙ ЦИКЛ</span><strong>{new Date(networkMonitor.latest.generated_at_ms).toLocaleTimeString("ru-RU")}</strong></div>
              <div><span>УСПЕШНЫЕ ПРОВЕРКИ</span><strong>{networkMonitor.latest.network_successes + networkMonitor.latest.dc_successes} / {networkMonitor.latest.network_total + networkMonitor.latest.dc_total}</strong></div>
            </div>
            <section className="panel">
              <div className="panel-heading"><div><h3>Сеть и TLS</h3><p>TCP/443, TLS handshake и HTTP-ответ</p></div></div>
              {networkMonitor.latest.network_checks.map(check => <details className="probe-row" key={check.host}>
                <summary className="probe-grid"><span>{check.host}</span><span>{compareResult(check)}</span><span>{check.elapsed_ms} мс</span></summary>
                <ConnectionDetails label="Напрямую" check={check}/>
              </details>)}
            </section>
            <section className="panel">
              <div className="panel-heading"><div><h3>Telegram DC и access points</h3><p>TCP-подключение к reference IPv4/IPv6 адресам на портах 80 и 443</p></div></div>
              {networkMonitor.latest.dc_checks.map((check, index) => <div className="diagnostic-row" key={`${check.address}-${check.port}-${index}`}><span className={check.reachable ? "diagnostic-dot success" : "diagnostic-dot"}/><div><b>{check.dc_label} · {check.address}:{check.port}</b><small>{check.address_family} · {check.source} · {check.outcome} · {check.detail}</small></div><strong>{check.elapsed_ms} мс</strong></div>)}
            </section>
          </> : <div className="empty-state"><div className="empty-icon"><Activity size={20}/></div><b>Мониторинг ещё не запускался</b><span>После запуска первый цикл начнётся сразу, затем проверки будут повторяться с интервалом 10 секунд.</span></div>}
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
