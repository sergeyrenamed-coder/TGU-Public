import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { RnmdReplay } from "./RnmdReplay";

export const DEFAULT_MODEL = "nvidia/nemotron-3.5-super-vl-120b-a12b";

export type AiView = {
  model: string;
  plan: { parts: number; gap_ms: number };
  calls: number; limit: number; waiting: boolean;
  decisions: number; changes: number; last_batch: string | null;
  lab: {
    baseline: number; verified: number; attempts: number; holds: number; scored: number;
    skipped: number; note: string; storage_ok: boolean;
    memory: {plan: {parts: number; gap_ms: number}; points: number; before_tls: number; after_tls: number;
      before_http: number; after_http: number}[];
  };
  last_answer: { parts: number; gap_ms: number; reason: string; explanation?: string } | null;
  problem: string | null;
  suspended: boolean;
  can_retry: boolean;
  retry_queued: boolean;
  events: { at_ms: number; kind: string; text: string }[];
};

export function NvidiaSettings({ model, setModel, locked, consent, setConsent }: {
  model: string; setModel: (v: string) => void; locked: boolean;
  consent: boolean; setConsent: (v: boolean) => void;
}) {
  const input = useRef<HTMLInputElement>(null);
  const [present, setPresent] = useState(false);
  const [dirty, setDirty] = useState(false);
  const [busy, setBusy] = useState(true);
  const [message, setMessage] = useState("");
  const [error, setError] = useState("");
  useEffect(() => {
    let mounted = true;
    setConsent(false);
    void invoke<boolean>("nvidia_key_present").then(value => {
      if (mounted) setPresent(value);
    }).catch(() => {
      if (mounted) setError("Не удалось открыть хранилище Windows.");
    }).finally(() => { if (mounted) setBusy(false); });
    return () => { mounted = false; };
  }, [setConsent]);
  async function run(action: "save" | "delete" | "test") {
    setBusy(true);
    setError("");
    setMessage("");
    setConsent(false);
    try {
      if (action === "test") {
        setMessage(await invoke<string>("nvidia_test", { model: model.trim() }));
      } else {
        if (action === "save") {
          await invoke("nvidia_save_key", { secret: input.current?.value ?? "" });
        } else {
          await invoke("nvidia_delete_key");
        }
        setPresent(action === "save");
        setMessage(action === "save" ? "Ключ сохранён в хранилище Windows." : "Ключ удалён.");
      }
    } catch (e) {
      setError(action === "test" ? String(e) : action === "save"
        ? "Ключ не сохранён. Проверь формат ключа и доступность хранилища Windows."
        : "Не удалось удалить ключ из Windows.");
    } finally {
      if (input.current) input.current.value = "";
      setDirty(false);
      setBusy(false);
    }
  }
  return <div className="nv-config">
    <div className="nv-heading"><b>NVIDIA API</b><span>{busy ? "Подожди…" : present ? "Ключ сохранён" : "Нет ключа"}</span></div>
    <label className="form-field"><span>API-ключ NVIDIA</span>
      <input type="password" autoComplete="off" ref={input} spellCheck={false} maxLength={1024}
        disabled={locked || busy} placeholder={present ? "Введи для замены ключа" : "Вставь ключ без Bearer"}
        onChange={event => { setDirty(!!event.currentTarget.value.trim()); setConsent(false); setMessage(""); setError(""); }}/>
    </label>
    <div className="nv-buttons">
      <button className="button secondary" disabled={locked || busy || !dirty} onClick={() => void run("save")}>{present ? "Заменить ключ" : "Сохранить ключ"}</button>
      {present && <button className="button secondary" disabled={locked || busy} onClick={() => void run("delete")}>Удалить ключ</button>}
    </div>
    <label className="form-field"><span>Модель NVIDIA</span>
      <input type="text" spellCheck={false} autoComplete="off" value={model} maxLength={120} disabled={busy || locked}
        onChange={event => { setModel(event.target.value); setConsent(false); setMessage(""); setError(""); }}/>
    </label>
    <div className="nv-buttons">
      <button className="button secondary" disabled={locked || busy || !present || dirty || !model.trim()} onClick={() => void run("test")}>Проверить API</button>
      <small>Один запрос без данных монитора</small>
    </div>
    {message && <p role="status">{message}</p>}
    {error && <p className="nv-error" role="alert">{error}</p>}
    <p>Для проверки API и запросов модели TGU использует системные настройки прокси Windows. Включать PAC в TGU для этого не нужно.</p>
    <p>Сначала монитор собирает два стабильных контрольных цикла. Модель предлагает число записей (1–16) и паузу (0–15 мс). После двух совпадающих проб с новым планом TGU сравнивает результаты и возвращает контрольный режим.</p>
    <p>На план даётся до трёх циклов. При нехватке данных оценки нет. Два пропуска подряд останавливают запросы к модели.</p>
    <p>До 5 запросов за запуск с интервалом от 30 секунд. Расходуется квота NVIDIA. Ключ хранится в Windows.</p>
    <label className="nv-consent">
      <input type="checkbox" checked={consent} disabled={!present || busy || locked || dirty || !model.trim()}
        onChange={e => setConsent(e.currentTarget.checked)}/>
      <span>Разрешаю отправлять в NVIDIA сводные показатели, параметры и последние 8 оценок для выбранной метки сети. В SQLite на этом ПК хранится до 100 оценок на метку. Адреса, метка и содержимое соединений в запрос не входят.</span>
    </label>
    <RnmdReplay model={model} disabled={locked || busy || !present || dirty || !model.trim()}/>
  </div>;
}

const labels: Record<string, string> = {
  memory: "ПАМЯТЬ", start: "СТАРТ", stop: "СТОП", probe: "ЗАМЕР", wire: "ЗАПИСЬ", request: "ЗАПРОС",
  summary: "ПОЧЕМУ", retry: "ПОВТОР", model: "МОДЕЛЬ", action: "РЕЖИМ", error: "ОШИБКА", result: "ИТОГ", pause: "ПАУЗА", limit: "ЛИМИТ"
};

export function NvidiaConsole({ ai, running, active, session }: { ai: AiView; running: boolean; active: boolean; session: number }) {
  const [retrying, setRetrying] = useState(false);
  const [retryError, setRetryError] = useState("");
  useEffect(() => {
    if (!ai.can_retry) { setRetrying(false); setRetryError(""); }
  }, [ai.can_retry, session]);
  async function retry() {
    setRetrying(true);
    setRetryError("");
    try {
      await invoke("nvidia_retry", { session });
    } catch (e) {
      setRetryError(String(e));
      setRetrying(false);
    }
  }
  const [follow, setFollow] = useState(true);
  const log = useRef<HTMLDivElement>(null);
  const last = ai.events.at(-1);
  useEffect(() => {
    if (follow && log.current) log.current.scrollTop = log.current.scrollHeight;
  }, [last?.at_ms, last?.text, follow]);
  const status = !active ? "Остановлен" : !running ? "Монитор на паузе" : ai.suspended || ai.lab.holds >= 2 ? "Запросы остановлены"
    : ai.waiting ? "Ожидаю решение" : ai.retry_queued ? "Повтор запланирован"
    : ai.plan.parts > 1 ? "Проверка плана" : ai.calls >= ai.limit ? "Лимит достигнут" : "Контроль";
  return <section className="panel settings-panel nv-console">
    <div className="panel-heading"><div><h3>Эксперименты NVIDIA</h3><p>{ai.model} · {status}</p></div>
      <span className="state-pill">API {ai.calls}/{ai.limit}</span>
    </div>
    <div className="nv-answer">
      <b>За сеанс · решений {ai.decisions} · планов принято {ai.changes} · оценено {ai.lab.scored} · без оценки {ai.lab.skipped}</b>
      <p role="status">{ai.lab.note || "Жду контрольные замеры."}</p>
      {ai.plan.parts > 1 && <p>Совпадающих замеров {ai.lab.verified}/2 · попыток {ai.lab.attempts}/3</p>}
      <details>
        <summary>История оценок · {ai.lab.memory.length} · {ai.lab.storage_ok ? "SQLite" : "в памяти"}</summary>
        <p>За изменение числа адресов с HTTP 2xx начисляется ±100 баллов, с успешным TLS ±10. Ноль означает неизменный итог. Пропуски не оцениваются.</p>
        {ai.lab.memory.map((x, i) => <p key={i}>
          <b>{x.points > 0 ? "+" : ""}{x.points}</b> · записей {x.plan.parts} · {x.plan.gap_ms} мс · TLS {x.before_tls} → {x.after_tls} · 2xx {x.before_http} → {x.after_http}
        </p>)}
      </details>
    </div>
    {ai.last_answer && <div className="nv-answer">
      <b>Последнее решение NVIDIA</b>
      {ai.last_batch && <p>{ai.last_batch}</p>}
      <p>{ai.last_answer.explanation ?? "Нет подходящего пояснения. Цель указана в журнале."}</p>
      <details>
        <summary>Показать проверенный JSON</summary>
        <pre>{JSON.stringify(ai.last_answer, null, 2)}</pre>
      </details>
    </div>}
    {ai.problem && <div className="nv-answer nv-issue" role="status">
      <b>Причина отклонения</b>
      <p>{ai.problem}</p>
      {active && running && ai.retry_queued && <small>{ai.waiting ? "Отправлен повторный запрос." : "Повтор запланирован с учётом интервала в 30 секунд."}</small>}
      {active && running && ai.can_retry && <button className="button secondary" disabled={retrying} onClick={() => void retry()}>
        {retrying ? "Повтор запланирован…" : "Повторить запрос"}
      </button>}
      {retryError && <p role="alert">{retryError}</p>}
    </div>}
    <div className="nv-heading"><span>До {ai.plan.parts} записей · пауза {ai.plan.gap_ms} мс</span>
      <label><input type="checkbox" checked={follow} onChange={e => setFollow(e.target.checked)}/> Автопрокрутка</label>
    </div>
    <div className="nv-log" role="log" ref={log} aria-label="События теста NVIDIA" tabIndex={0}>
      {ai.events.map((event, i) => <div key={i} data-kind={event.kind}>
        <time>{new Date(event.at_ms).toLocaleTimeString("ru-RU")}</time>
        <b>{labels[event.kind] ?? event.kind}</b><span>{event.text}</span>
      </div>)}
    </div>
    <small>Причина выбора и результаты тестов · последние 80 событий в памяти TGU. Записи в сокет не равны числу сетевых пакетов.</small>
  </section>;
}
