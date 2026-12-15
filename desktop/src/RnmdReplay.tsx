import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";

type Stats = { total: number; http: number; tls: number; success_ms: number; via_b: number };
type Attempt = { code: string | null; result: Stats | null; issue: string | null };
type Replay = {
  id: number; synthetic: boolean; running: boolean; status: string; calls: number; cycles: number; excluded: number;
  controls: Stats[]; attempts: Attempt[]; best: number | null;
  validation: Stats | null; validation_controls: Stats[] | null;
};

const issues: Record<string, string> = {
  compile_error: "Ошибка компиляции", invalid_response: "Некорректный ответ модели",
  runtime_error: "Ошибка выполнения или превышен лимит", invalid_route: "Неизвестный маршрут",
  invalid_memory: "Нарушены ограничения памяти", unsupported_syntax: "Недопустимый код",
  repeated_choices: "Повтор решений предыдущей программы",
};

function Results({ title, data }: { title: string; data: Stats }) {
  return <div className="replay-row">
    <strong>{title}</strong>
    <span>HTTP 2xx {data.http}/{data.total}</span>
    <span>TLS {data.tls}/{data.total}</span>
    <span>{data.http ? Math.round(data.success_ms / data.http) + " мс в среднем для 2xx" : "Нет ответов 2xx"}</span>
  </div>;
}

export function RnmdReplay({ model, disabled }: { model: string; disabled: boolean }) {
  const [view, setView] = useState<Replay | null>(null);
  const [consent, setConsent] = useState(false);
  const [synthetic, setSynthetic] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const owner = useRef(0);
  const mounted = useRef(false);
  useEffect(() => { setConsent(false); }, [model, disabled, synthetic]);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      if (owner.current) void invoke("replay_stop", {id: owner.current}).catch(() => undefined);
    };
  }, []);
  useEffect(() => {
    let closed = false;
    let timer: ReturnType<typeof setTimeout>;
    async function poll() {
      try {
        const data = await invoke<Replay>("replay_status");
        if (!closed && !owner.current && data.id) setView(data);
        if (!closed && owner.current === data.id) {
          setView(data);
          if (!data.running) owner.current = 0;
        }
        if (!closed && (data.running || owner.current)) timer = setTimeout(poll, 800);
      } catch {
        if (!closed) {
          setError("Нет ответа лаборатории.");
          if (owner.current) timer = setTimeout(poll, 1500);
        }
      }
    }
    void poll();
    return () => { closed = true; clearTimeout(timer); };
  }, [busy]);
  async function toggle() {
    setBusy(true);
    setError("");
    try {
      if (view?.running) {
        await invoke("replay_stop", { id: view.id });
        owner.current = 0;
      } else {
        const data = await invoke<Replay>("replay_start", { model: model.trim(), consent, synthetic });
        if (!mounted.current) {
          await invoke("replay_stop", { id: data.id });
          return;
        }
        owner.current = data.id;
        setView(data);
        setConsent(false);
      }
    } catch (e) { setError(String(e)); }
    finally { if (mounted.current) setBusy(false); }
  }
  return <section className="nv-answer replay">
    <div className="nv-heading"><b>Лаборатория кода · симуляция</b><span>Rhai · API {view?.calls ?? 0}/5</span></div>
    <p>Модель пишет программы выбора маршрута для виртуальных соединений. Изменения к сети Windows не применяются.</p>
    <label className="form-field"><span>Источник данных</span>
      <select value={synthetic ? "synthetic" : "monitor"} disabled={busy || view?.running}
        onChange={e => setSynthetic(e.target.value === "synthetic")}>
        <option value="monitor">Последний журнал RNMD</option>
        <option value="synthetic">Учебный стенд · искусственные данные</option>
      </select>
    </label>
    <small>{synthetic
        ? "36 искусственных циклов с задержками и сбоями. Подходит для проверки генерации без журнала."
        : "Нужно минимум 6 полных парных циклов. A — напрямую, B — через RNMD. При одинаковых результатах запросы не расходуются."}
      {" "}Последняя треть циклов отложена для проверки. Критерии по порядку — HTTP 2xx, TLS, время успешных ответов.</small>
    {!view?.running && <label className="nv-consent">
      <input type="checkbox" checked={consent} disabled={disabled || busy} onChange={e => setConsent(e.currentTarget.checked)}/>
      <span>Разрешаю отправить в NVIDIA итоги симуляции и лучший сгенерированный код. До пяти запросов с интервалом 30 секунд.</span>
    </label>}
    <div className="nv-buttons">
      <button className="button secondary" disabled={busy || (!view?.running && (disabled || !consent))}
        onClick={() => void toggle()}>{view?.running ? "Остановить симуляцию" : "Сгенерировать и проверить код"}</button>
      {view?.running && <small>При выходе из этого раздела серия остановится.</small>}
    </div>
    {error && <p className="nv-error" role="alert">{error}</p>}
    {view && view.id > 0 && <>
      <p><b>{view.synthetic ? "Результат · искусственные данные" : "Результат · повтор журнала"}</b></p>
      <p role="status">{view.status}</p>
      {view.cycles > 0 && <small>Взято циклов {view.cycles} · исключено {view.excluded} · первый цикл задаёт исходные данные.</small>}
      {view.validation && view.validation_controls && view.best !== null && <div className="replay-final">
        <b>Отложенная проверка · симуляция</b>
        <Results title="A" data={view.validation_controls[0]}/>
        <Results title="B" data={view.validation_controls[1]}/>
        <Results title={"Код №" + (view.best + 1)} data={view.validation}/>
        {view.validation.http === 0 && <p>Программа не получила ни одного HTTP 2xx на отложенных записях.</p>}
      </div>}
      {view.cycles > 0 && <>
        <p>Подбор на первых циклах</p>
        <Results title="A" data={view.controls[0]}/><Results title="B" data={view.controls[1]}/>
        {view.attempts.map((a,i) => <details key={i}>
          <summary>Программа №{i+1} {view.best === i ? "· выбрана" : ""} {a.issue ? "· без оценки" : ""}</summary>
          {a.result && <Results title={"B выбран " + a.result.via_b + " раз"} data={a.result}/>}
          {a.issue && <p>{issues[a.issue] ?? "Проверка отклонена"}</p>}
          {a.code && <pre>{a.code}</pre>}
        </details>)}
      </>}
    </>}
  </section>;
}
