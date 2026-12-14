import { useState } from "react";

type Metrics = { tcp_ms: number | null; retrans_bytes: number | null };
export type TrafficPoint = { network: string; mode: string; timestamp: number; direct: Metrics; proxy: Metrics };
type Tally = { total: number; replies: number; missing: number };
type Row = {
  network: string; mode: string; route: string; cycles: number; total: number; replies: number;
  ok_2xx: number; tls_timeouts: number; samples: number; repeats: number; v4: Tally; v6: Tally;
  media_ok: number; media_total: number; ws_ok: number; ws_total: number; conclusion: string;
};
export type Report = { rows: Row[]; comparisons: string[] };
export type ExtendedCheck = {
  host: string; proxy?: unknown; family?: "IPv4" | "IPv6"; media: boolean;
  outcome: string; classification: string; media_bytes: number | null; http_status: number | null;
};

export function NetworkPicker({ value, locked, change }: {
  value: string; locked: boolean; change: (value: string) => void;
}) {
  return <label className="form-field">
    <span>Сеть для сравнения</span>
    <select value={value} disabled={locked} onChange={event => change(event.target.value)}>
      {["Без метки", "Orion ТК", "МегаФон", "Сеть A", "Сеть B"].map(n => <option key={n}>{n}</option>)}
    </select>
    <small>{locked ? "Перед сменой сети останови монитор." : "Метка задаётся вручную. Для сравнения сохрани тот же режим и оставь TGU открытым."}</small>
  </label>;
}

function Chart({ points, field, title, unit }: {
  points: TrafficPoint[]; field: keyof Metrics; title: string; unit: string;
}) {
  const values = points.flatMap(p => [p.direct[field], p.proxy[field]]).filter((v): v is number => v != null);
  const max = Math.max(1, ...values);
  const last = points.at(-1);
  const show = (v?: number | null) => v == null ? "—" : v.toLocaleString("ru-RU") + " " + unit;
  const time = (p: TrafficPoint) => new Date(p.timestamp).toLocaleTimeString("ru-RU");
  return <div className="rn-chart">
    <b>{title}</b>
    <div className="rn-legend"><span>Напрямую {show(last?.direct[field])}</span><span>RNMD {show(last?.proxy[field])}</span></div>
    {!values.length || !last ? <p>Нет доступных замеров</p> : <>
      <small>Максимум {show(Math.max(...values))}</small>
      <svg viewBox="0 0 480 96" role="img" aria-label={title} preserveAspectRatio="none">
        <path d="M4 5H476 M4 48H476 M4 91H476" stroke="#333" />
        {(["direct", "proxy"] as const).map(route => {
          const xy = (v: number, i: number) => [4 + 472 * i / Math.max(1, points.length - 1), 91 - v / max * 86];
          const color = route === "direct" ? "#e5e5e5" : "#79d6c6";
          return <g key={route}>{points.map((point, i) => {
            const v = point[route][field];
            if (v == null) return null;
            const prev = points[i - 1]?.[route][field];
            const [x,y] = xy(v,i);
            const [x0,y0] = xy(prev ?? v,i-1);
            return <g key={point.timestamp}>
              {prev != null && point.timestamp - points[i-1].timestamp < 25000 &&
                <line x1={x0} y1={y0} x2={x} y2={y} stroke={color} strokeWidth="1.8"
                  strokeDasharray={route === "proxy" ? "5 3" : undefined}/>}
              <circle cx={x} cy={y} r={route === "direct" ? 2.8 : 1.8} fill={color}>
                <title>{time(point)} · {route === "direct" ? "Напрямую" : "RNMD"} · {show(v)}</title>
              </circle>
            </g>;
          })}</g>;
        })}
      </svg>
      <div className="rn-axis"><span>{time(points[0])}</span><span>{time(last)}</span></div>
    </>}
  </div>;
}

function ratio(ok: number, total: number) { return total ? ok + "/" + total : "—"; }

export function MonitorPanel({ report, history, extra, at }: {
  report: Report; history: TrafficPoint[]; extra?: ExtendedCheck[]; at?: number | null;
}) {
  const [selected, setSelected] = useState("");
  const modes = Array.from(new Set(history.map(p => p.mode))).reverse();
  const mode = modes.includes(selected) ? selected : history.at(-1)?.mode;
  const points = history.filter(p => p.mode === mode);
  if (!report.rows.length) return null;
  return <>
    <section className="panel settings-panel rn-report">
      <div className="panel-heading"><div><h3>Сравнение сетей</h3><p>Девять доменов YouTube и Discord · за время работы TGU</p></div></div>
      {report.comparisons.length ? report.comparisons.map(line => <p key={line}>{line}</p>) :
        <p>Чтобы сравнить сети, останови монитор, смени подключение и метку, затем запусти монитор с теми же настройками RNMD.</p>}
      <div className="rn-table-wrap"><table>
        <thead><tr><th>Сеть и маршрут</th><th>Циклы</th><th>HTTP</th><th>2xx</th><th>Таймаут TLS</th><th>Повторы TCP</th></tr></thead>
        <tbody>{report.rows.map(r => <tr key={r.network + r.mode + r.route}>
          <td>{r.network} · {r.route}<small>{r.mode}</small></td>
          <td>{r.cycles}</td><td>{ratio(r.replies,r.total)}</td><td>{r.ok_2xx}</td>
          <td>{r.tls_timeouts}</td><td>{ratio(r.repeats,r.samples)}</td>
        </tr>)}</tbody>
      </table></div>
      <details className="probe-row"><summary>Выводы по сетям и маршрутам</summary>
        {report.rows.map(r => <div className="probe-details" key={r.network + r.mode + r.route}>
          <b>{r.network} · {r.mode} · {r.route}</b>
          <div>{r.conclusion}</div>
          <div>HTTP по IPv4 {ratio(r.v4.replies,r.v4.total)} · по IPv6 {ratio(r.v6.replies,r.v6.total)} · без адреса IPv6 {r.v6.missing}</div>
          <div>Изображения {ratio(r.media_ok,r.media_total)} · Discord Hello {ratio(r.ws_ok,r.ws_total)}</div>
        </div>)}
      </details>
      <p>Повторы TCP — соединения с повторной передачей среди тех, где Windows вернула статистику.</p>
    </section>
    {points.length > 0 && <section className="panel settings-panel rn-report">
      <div className="panel-heading"><div><h3>Задержка и повторы</h3><p>До 120 последних циклов · пропуски означают отсутствие данных</p></div></div>
      <label className="form-field"><span>Серия измерений</span><select value={selected && modes.includes(selected) ? selected : ""} onChange={e => setSelected(e.target.value)}>
        <option value="">Последняя · {history.at(-1)?.mode}</option>
        {modes.map(m => <option key={m}>{m}</option>)}
      </select></label>
      <div className="rn-charts">
        <Chart points={points} field="tcp_ms" unit="мс" title="Медиана подключения TCP"/>
        <Chart points={points} field="retrans_bytes" unit="Б" title="Повторно за цикл"/>
      </div>
    </section>}
    {!!extra?.length && <section className="panel settings-panel rn-report">
      <div className="panel-heading"><div><h3>Семейства IP и медиа</h3>
        <p>Последняя расширенная проверка · {at ? new Date(at).toLocaleTimeString("ru-RU") : "—"} · {history.at(-1)?.mode}</p></div></div>
      <div className="rn-table-wrap"><table>
        <thead><tr><th>Изображение</th><th>Напрямую</th><th>RNMD</th></tr></thead>
        <tbody>{extra.filter(c => c.media && !c.proxy).map(c => {
          const result = (v?: ExtendedCheck) => !v ? "—" : v.outcome === "media_ok" ? v.media_bytes + " Б" : v.classification + (v.http_status ? " · " + v.http_status : "");
          return <tr key={c.host}><td>{c.host === "i.ytimg.com" ? "Миниатюра YouTube" : "Аватар Discord"}</td>
            <td>{result(c)}</td><td>{result(extra.find(v => v.media && v.proxy && v.host === c.host))}</td></tr>;
        })}</tbody>
      </table></div>
      <p>Получение изображений не подтверждает воспроизведение видео или работу голоса.</p>
      <details className="probe-row"><summary>IPv4 и IPv6 по каждому домену</summary>
        <div className="rn-table-wrap"><table>
          <thead><tr><th>Домен и маршрут</th><th>IPv4</th><th>IPv6</th></tr></thead>
          <tbody>{extra.filter(c => c.family === "IPv4").map(c => {
            const v6 = extra.find(t => t.family === "IPv6" && !!t.proxy === !!c.proxy && t.host === c.host);
            const label = (v?: ExtendedCheck) => v?.http_status ? "HTTP " + v.http_status : v?.classification ?? "—";
            return <tr key={c.host + String(!!c.proxy)}><td>{c.host}<small>{c.proxy ? "RNMD" : "Напрямую"}</small></td><td>{label(c)}</td><td>{label(v6)}</td></tr>;
          })}</tbody>
        </table></div>
      </details>
    </section>}
  </>;
}
