import { css, run } from 'uebersicht';

export const refreshFrequency = 5000;

export const command =
  'PATH="/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:$HOME/.local/bin:$PATH" /usr/bin/env python3 "$HOME/Scripts/widgets/fetch_dock.py"';

const ACTION = '"$HOME/Scripts/widgets/actions.sh"';

const execAction = (args) => {
  run(`PATH="/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:$HOME/.local/bin:$PATH" ${ACTION} ${args}`);
};

const sq = (s) => `'${String(s || '').replace(/'/g, "'\\''")}'`;

export const className = css`
  bottom: 18px;
  left: 50%;
  transform: translateX(-50%);
  width: auto;
  font-family: -apple-system, BlinkMacSystemFont, "SF Pro Text", "SF Pro Display", system-ui, sans-serif;
  font-size: 12px;
  line-height: 1.4;
  color: #282930;
  z-index: 10;
  user-select: none;
  -webkit-font-smoothing: antialiased;
  box-sizing: border-box;
  overflow: visible;

  * {
    box-sizing: border-box;
  }

  .dock-bar {
    display: inline-flex;
    align-items: center;
    gap: 2px;
    padding: 6px 8px;
    border-radius: 20px;
    backdrop-filter: blur(28px) saturate(145%);
    -webkit-backdrop-filter: blur(28px) saturate(145%);
    border: 1px solid rgba(40, 41, 48, 0.12);
    box-shadow: 0 12px 32px rgba(37, 38, 45, 0.12), inset 0 1px 0 rgba(255, 255, 255, 0.78);
    overflow: visible;
  }

  .dock-item {
    position: relative;
    display: flex;
    align-items: center;
  }

  .dock-trigger {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 6px 11px;
    border-radius: 13px;
    font-size: 12.5px;
    font-weight: 500;
    letter-spacing: -0.01em;
    white-space: nowrap;
    cursor: default;
    transition: background 150ms ease, color 150ms ease;
  }

  .dock-item:hover .dock-trigger {
    background: rgba(40, 41, 48, 0.085);
  }

  .dock-meta {
    font-size: 11px;
    font-weight: 400;
    opacity: 0.56;
    font-variant-numeric: tabular-nums;
  }

  .dock-sep {
    width: 1px;
    height: 18px;
    background: rgba(40, 41, 48, 0.12);
    margin: 0 6px;
  }

  .dock-clock {
    padding: 0 8px 0 4px;
    font-size: 12px;
    font-weight: 600;
    font-variant-numeric: tabular-nums;
    letter-spacing: -0.01em;
    opacity: 0.85;
    white-space: nowrap;
  }

  .dock-agy-btn {
    background: transparent;
    border: none;
    border-radius: 11px;
    color: inherit;
    font-family: inherit;
    font-size: 12px;
    font-weight: 600;
    padding: 5px 9px;
    cursor: pointer;
    opacity: 0.72;
    line-height: 1.2;
    transition: background 140ms ease, opacity 140ms ease;
  }

  .dock-agy-btn:hover {
    background: rgba(40, 41, 48, 0.09);
    opacity: 1;
  }

  /* Seamless upward hover popover */
  .popover-wrap {
    position: absolute;
    bottom: 100%;
    left: 50%;
    transform: translateX(-50%) translateY(8px) scale(0.985);
    padding-bottom: 14px;
    opacity: 0;
    visibility: hidden;
    pointer-events: none;
    transition: opacity 170ms ease, transform 180ms cubic-bezier(0.2, 0.8, 0.2, 1), visibility 170ms ease;
    z-index: 30;
  }

  .dock-item:hover .popover-wrap {
    opacity: 1;
    visibility: visible;
    pointer-events: auto;
    transform: translateX(-50%) translateY(0) scale(1);
  }

  .popover-card {
    width: 318px;
    border-radius: 16px;
    padding: 15px 17px;
    backdrop-filter: blur(30px) saturate(150%);
    -webkit-backdrop-filter: blur(30px) saturate(150%);
    border: 1px solid rgba(40, 41, 48, 0.11);
    box-shadow: 0 18px 46px rgba(37, 38, 45, 0.16), inset 0 1px 0 rgba(255, 255, 255, 0.82);
  }

  .popover-card-narrow {
    width: 306px;
  }

  .card-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    margin-bottom: 10px;
  }

  .title-wrap {
    display: flex;
    align-items: center;
    gap: 7px;
    min-width: 0;
  }

  .title {
    font-size: 13px;
    font-weight: 600;
    letter-spacing: -0.015em;
    white-space: nowrap;
  }

  .title-click {
    cursor: pointer;
  }

  .title-click:hover {
    opacity: 0.72;
  }

  .subtitle {
    font-size: 11px;
    opacity: 0.54;
    white-space: nowrap;
  }

  .hdr-actions {
    display: flex;
    align-items: center;
    gap: 4px;
    flex-shrink: 0;
  }

  .status-pill {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    font-size: 11px;
    opacity: 0.66;
    white-space: nowrap;
  }

  .dot {
    width: 6px;
    height: 6px;
    border-radius: 999px;
    flex-shrink: 0;
    background: rgba(40, 41, 48, 0.22);
  }

  .dot-live {
    background: #2e7d5b;
  }

  .dot-warn {
    background: #b07219;
  }

  .mono {
    font-family: "JetBrainsMono Nerd Font", ui-monospace, Menlo, monospace;
  }

  .tabular {
    font-variant-numeric: tabular-nums;
  }

  .muted {
    font-size: 11px;
    opacity: 0.56;
    overflow-wrap: anywhere;
  }

  .clock-right {
    text-align: right;
    line-height: 1.2;
  }

  .clock-time {
    font-size: 12.5px;
    font-weight: 600;
    font-variant-numeric: tabular-nums;
  }

  .clock-date {
    font-size: 10.5px;
    opacity: 0.54;
  }

  .pomo-main {
    display: flex;
    align-items: flex-end;
    justify-content: space-between;
    margin-bottom: 13px;
  }

  .pomo-timer {
    font-family: "SF Pro Display", -apple-system, BlinkMacSystemFont, system-ui, sans-serif;
    font-size: 36px;
    font-weight: 600;
    letter-spacing: -0.035em;
    line-height: 1;
    font-variant-numeric: tabular-nums;
  }

  .cycle-wrap {
    display: flex;
    flex-direction: column;
    align-items: flex-end;
    gap: 4px;
    padding-bottom: 2px;
  }

  .cycle-dots {
    display: flex;
    align-items: center;
    gap: 5px;
  }

  .c-dot {
    width: 6px;
    height: 6px;
    border-radius: 999px;
    background: rgba(40, 41, 48, 0.16);
  }

  .c-dot-filled {
    background: #282930;
  }

  .controls {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
  }

  .btn-group {
    display: flex;
    align-items: center;
    gap: 3px;
  }

  .pill-primary {
    background: #282930;
    color: #edeef2;
    border: none;
    border-radius: 999px;
    font-family: inherit;
    font-size: 11.5px;
    font-weight: 500;
    padding: 5px 12px;
    cursor: pointer;
    line-height: 1.2;
    transition: opacity 140ms ease, transform 100ms ease;
  }

  .pill-primary:hover {
    opacity: 0.86;
  }

  .pill-primary:active {
    transform: scale(0.97);
  }

  .pill-compact {
    font-size: 10.5px;
    padding: 3px 9px;
  }

  .ghost {
    background: transparent;
    border: none;
    border-radius: 7px;
    color: inherit;
    font-family: inherit;
    font-size: 11px;
    font-weight: 500;
    padding: 3.5px 7px;
    cursor: pointer;
    opacity: 0.72;
    line-height: 1.25;
    transition: background 140ms ease, opacity 140ms ease;
  }

  .ghost:hover {
    background: rgba(40, 41, 48, 0.08);
    opacity: 1;
  }

  .ghost-active {
    background: #282930;
    color: #edeef2;
    border-radius: 999px;
    padding: 4px 9px;
    opacity: 1;
  }

  .ghost-active:hover {
    background: #3d3f4a;
  }

  .ghost-icon {
    padding: 3.5px 6px;
    font-size: 11.5px;
  }

  .hairline {
    height: 1px;
    background: rgba(40, 41, 48, 0.08);
    margin: 10px 0;
  }

  .row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    padding: 6px 4px;
    margin: 0 -4px;
    border-radius: 8px;
    border-bottom: 1px solid rgba(40, 41, 48, 0.06);
  }

  .row:last-child {
    border-bottom: none;
    padding-bottom: 2px;
  }

  .row-click {
    cursor: pointer;
    transition: background 130ms ease;
  }

  .row-click:hover {
    background: rgba(40, 41, 48, 0.055);
  }

  .ev-grid {
    display: grid;
    grid-template-columns: 62px 1fr auto;
    align-items: baseline;
    gap: 8px;
    width: 100%;
  }

  .ev-time {
    font-size: 11px;
    opacity: 0.56;
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }

  .ev-title {
    font-size: 12px;
    font-weight: 500;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .ev-day {
    font-size: 10.5px;
    opacity: 0.52;
    white-space: nowrap;
  }

  .sub-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin-bottom: 4px;
  }

  .sub-title {
    font-size: 11.5px;
    font-weight: 600;
    opacity: 0.78;
  }

  .task-row {
    display: flex;
    align-items: baseline;
    gap: 7px;
    padding: 3px 0;
    font-size: 12px;
  }

  .task-circle {
    font-size: 10px;
    opacity: 0.38;
    flex-shrink: 0;
  }

  .task-text {
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .stat-row {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    margin-bottom: 6px;
  }

  .stat-main {
    font-size: 16px;
    font-weight: 600;
    letter-spacing: -0.02em;
    font-variant-numeric: tabular-nums;
  }

  .stat-unit {
    font-size: 12px;
    font-weight: 400;
    opacity: 0.6;
  }

  .progress-track {
    width: 100%;
    height: 4px;
    border-radius: 999px;
    background: rgba(40, 41, 48, 0.1);
    overflow: hidden;
    margin-bottom: 6px;
  }

  .progress-fill {
    height: 100%;
    border-radius: 999px;
    background: #282930;
  }

  .next-label {
    font-size: 10.5px;
    opacity: 0.52;
    margin-bottom: 2px;
  }

  .next-title {
    font-size: 12px;
    font-weight: 500;
    line-height: 1.38;
    display: -webkit-box;
    -webkit-line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }

  .commit-line {
    font-size: 11px;
    opacity: 0.66;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .geom-actions {
    display: flex;
    align-items: center;
    gap: 4px;
    margin-top: 6px;
    margin-left: -7px;
  }

  .heatmap-wrap {
    margin: 10px 0 12px;
    display: flex;
    justify-content: center;
  }

  .repo-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    padding: 6px 5px;
    margin: 0 -5px;
    border-radius: 8px;
    border-bottom: 1px solid rgba(40, 41, 48, 0.06);
    cursor: pointer;
    transition: background 130ms ease;
  }

  .repo-row:last-child {
    border-bottom: none;
    padding-bottom: 2px;
  }

  .repo-row:hover {
    background: rgba(40, 41, 48, 0.06);
  }

  .repo-left {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }

  .repo-name {
    font-size: 12px;
    font-weight: 500;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .repo-status {
    font-size: 10.5px;
    opacity: 0.54;
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
    flex-shrink: 0;
  }

  .repo-status-active {
    opacity: 0.82;
    font-weight: 500;
  }

  .hw-left {
    display: flex;
    align-items: center;
    gap: 7px;
    min-width: 0;
  }

  .hw-label {
    font-size: 11.5px;
    font-weight: 600;
    flex-shrink: 0;
  }

  .hw-val {
    font-size: 11.5px;
    opacity: 0.78;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .hw-val-muted {
    opacity: 0.48;
  }

  .metrics {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 12px;
    margin-top: 10px;
    padding-top: 10px;
    border-top: 1px solid rgba(40, 41, 48, 0.08);
  }

  .metric-head {
    display: flex;
    justify-content: space-between;
    font-size: 10.5px;
    opacity: 0.65;
    margin-bottom: 4px;
    font-variant-numeric: tabular-nums;
  }

  .bar-track {
    width: 100%;
    height: 3px;
    border-radius: 999px;
    background: rgba(40, 41, 48, 0.1);
    overflow: hidden;
  }

  .bar-fill {
    height: 100%;
    border-radius: 999px;
    background: #282930;
  }

  .tools-line {
    margin-top: 8px;
    font-size: 10.5px;
    opacity: 0.56;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .copy-hint {
    font-size: 10px;
    opacity: 0;
    transition: opacity 130ms ease;
    flex-shrink: 0;
  }

  .row-click:hover .copy-hint {
    opacity: 0.62;
  }

  .spark-grid {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 12px;
    margin-top: 10px;
    padding-top: 10px;
    border-top: 1px solid rgba(40, 41, 48, 0.08);
  }

  .spark-col {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .spark-svg {
    width: 100%;
    height: 34px;
    display: block;
    overflow: visible;
  }

  .disk-row {
    margin-top: 9px;
    padding-top: 8px;
    border-top: 1px solid rgba(40, 41, 48, 0.07);
  }
`;

const Sparkline = ({ values, id, width = 128, height = 34 }) => {
  const arr = Array.isArray(values) && values.length >= 2 ? values : [0, 0];
  const padY = 3;
  const innerH = height - padY * 2;
  const stepX = width / Math.max(1, arr.length - 1);
  const clamp = (v) => Math.max(0, Math.min(100, Number(v) || 0));
  const points = arr.map((v, i) => {
    const x = i * stepX;
    const y = padY + innerH - (clamp(v) / 100) * innerH;
    return [x, y];
  });
  const lineD = points
    .map((p, i) => `${i === 0 ? 'M' : 'L'} ${p[0].toFixed(1)} ${p[1].toFixed(1)}`)
    .join(' ');
  const areaD = `${lineD} L ${width.toFixed(1)} ${height} L 0 ${height} Z`;
  const last = points[points.length - 1];
  const gradId = `seq-spark-${id}`;

  return (
    <svg className="spark-svg" viewBox={`0 0 ${width} ${height}`} preserveAspectRatio="none">
      <defs>
        <linearGradient id={gradId} x1="0" y1="0" x2="0" y2="1">
          <stop offset="0%" stopColor="#282930" stopOpacity="0.18" />
          <stop offset="100%" stopColor="#282930" stopOpacity="0" />
        </linearGradient>
      </defs>
      <line
        x1="0"
        y1={(height / 2).toFixed(1)}
        x2={width}
        y2={(height / 2).toFixed(1)}
        stroke="rgba(40, 41, 48, 0.08)"
        strokeWidth="1"
        strokeDasharray="2 2"
      />
      <path d={areaD} fill={`url(#${gradId})`} />
      <path
        d={lineD}
        fill="none"
        stroke="#282930"
        strokeWidth="1.45"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
      <circle cx={last[0]} cy={last[1]} r="2.4" fill="#282930" />
    </svg>
  );
};

function hexToRgba(hex, alpha) {
  const clean = (hex || '#edeef2').replace('#', '');
  if (clean.length !== 6) return `rgba(237, 238, 242, ${alpha})`;
  const r = parseInt(clean.slice(0, 2), 16);
  const g = parseInt(clean.slice(2, 4), 16);
  const b = parseInt(clean.slice(4, 6), 16);
  return `rgba(${r}, ${g}, ${b}, ${alpha})`;
}

function heatColor(count) {
  if (!count || count <= 0) return 'rgba(40, 41, 48, 0.075)';
  if (count === 1) return '#b9bcc8';
  if (count <= 3) return '#848899';
  if (count <= 6) return '#525666';
  return '#25262d';
}

export const render = ({ output, error }) => {
  if (error) {
    return (
      <div className="dock-bar" style={{ background: 'rgba(237,238,242,0.78)' }}>
        <span className="dock-trigger">Sequoia</span>
        <span className="muted" style={{ paddingRight: 8 }}>{String(error).slice(0, 80)}</span>
      </div>
    );
  }

  let data = null;
  try {
    data = JSON.parse(output || '{}');
  } catch (e) {
    return (
      <div className="dock-bar" style={{ background: 'rgba(237,238,242,0.78)' }}>
        <span className="dock-trigger">Sequoia · Cargando…</span>
      </div>
    );
  }

  const theme = data.theme || {};
  const dockStyle = {
    background: hexToRgba(theme.background || '#edeef2', 0.72),
    color: theme.foreground || '#282930',
  };
  const popStyle = {
    background: hexToRgba(theme.background || '#edeef2', 0.84),
    color: theme.foreground || '#282930',
  };

  const clock = data.clock || { time: '--:--', date: '' };
  const pomo = data.pomodoro || {
    running: false,
    state: 'work',
    remaining_fmt: '25:00',
    cycles: 0,
    cycles_interval: 4,
    reading_mode: false,
  };
  const cal = data.calendar || { events: [] };
  const tasks = data.tasks || { open: [], open_total: 0, done_count: 0 };
  const geom = data.geometry || { exists: false };
  const kandly = data.kandly || { online: false };
  const kandlyWorker = kandly.worker || {};
  const kandlyIpad = kandly.ipad || {};
  const kandlyFsrs = kandly.fsrs || {};
  const kandlyModels = kandly.local_models || {};
  const kandlyNotebooks = kandly.recent_notebooks || [];
  const kandlyLoaded = kandlyModels.loaded_slots || [];
  const gh = data.github || { user: 'AngelGab3', total: 0, streak: 0, weeks: [] };
  const repos = data.repos || [];
  const hw = data.hardware || {
    serial: [],
    midi: [],
    network: { ip: '', iface: 'Sin red' },
    disk: { used_gb: 0, total_gb: 0, free_gb: 0, pct: 0 },
    compute: {
      cpu_pct: 0,
      mem_used_gb: 0,
      mem_total_gb: 8,
      mem_pct: 0,
      cpu_history: [],
      mem_history: [],
      active_tools: [],
    },
  };
  const compute = hw.compute || {};
  const net = hw.network || { ip: '', iface: 'Sin red' };
  const disk = hw.disk || { used_gb: 0, total_gb: 0, free_gb: 0, pct: 0 };
  const midiConnected = (hw.midi || []).length > 0;
  const serialConnected = (hw.serial || []).length > 0;
  const hwConnected = midiConnected || serialConnected;
  const anyRepoDirty = repos.some((r) => r.dirty > 0 || r.ahead > 0);
  const agendaCount = (cal.events || []).length + (tasks.open_total || 0);

  const phaseSub =
    pomo.state === 'short_break' ? 'Descanso' : pomo.state === 'long_break' ? 'Pausa larga' : '';
  const dotCount = pomo.cycles_interval || 4;
  const filledDots =
    pomo.cycles % dotCount === 0 && pomo.cycles > 0 && pomo.state !== 'work'
      ? dotCount
      : pomo.cycles % dotCount;

  const weeks = gh.weeks || [];
  const cell = 15;
  const gap = 4;
  const svgW = Math.max(1, weeks.length) * (cell + gap) - gap;
  const svgH = 7 * (cell + gap) - gap;

  return (
    <div className="dock-bar" style={dockStyle}>
      {/* 1. ENFOQUE */}
      <div className="dock-item">
        <div className="popover-wrap">
          <div className="popover-card popover-card-narrow" style={popStyle}>
            <div className="card-header">
              <div className="title-wrap">
                <span className={`dot ${pomo.running ? 'dot-live' : ''}`} />
                <span className="title">Enfoque</span>
                {phaseSub && <span className="subtitle">{phaseSub}</span>}
              </div>
              <div className="clock-right">
                <div className="clock-time">{clock.time}</div>
                <div className="clock-date">{clock.date}</div>
              </div>
            </div>

            <div className="pomo-main">
              <div className="pomo-timer">{pomo.remaining_fmt}</div>
              <div className="cycle-wrap">
                <div className="cycle-dots">
                  {Array.from({ length: dotCount }).map((_, idx) => (
                    <span key={idx} className={`c-dot ${idx < filledDots ? 'c-dot-filled' : ''}`} />
                  ))}
                </div>
                <span className="muted tabular">
                  {pomo.cycles} {pomo.cycles === 1 ? 'ciclo' : 'ciclos'}
                </span>
              </div>
            </div>

            <div className="controls">
              <div className="btn-group">
                <button className="pill-primary" onClick={() => execAction('pomo-toggle')}>
                  {pomo.running ? '⏸ Pausar' : '▶ Iniciar'}
                </button>
                <button
                  className="ghost ghost-icon"
                  title="Siguiente fase"
                  onClick={() => execAction('pomo-skip')}
                >
                  ⏭
                </button>
                <button
                  className="ghost ghost-icon"
                  title="Reiniciar"
                  onClick={() => execAction('pomo-reset')}
                >
                  ↺
                </button>
              </div>
              <div className="btn-group">
                <button
                  className={`ghost ${pomo.reading_mode ? 'ghost-active' : ''}`}
                  title="Alternar escala de grises"
                  onClick={() => execAction('toggle-reading')}
                >
                  E-Ink
                </button>
                <button
                  className="ghost"
                  title="Abrir Antigravity CLI (Alt+G)"
                  onClick={() => execAction('open-agy')}
                >
                  ✦ Agy
                </button>
              </div>
            </div>
          </div>
        </div>
        <div className="dock-trigger">
          <span className={`dot ${pomo.running ? 'dot-live' : ''}`} />
          <span>Enfoque</span>
          {pomo.running && <span className="dock-meta">{pomo.remaining_fmt}</span>}
        </div>
      </div>

      {/* 2. AGENDA Y DIARIO */}
      <div className="dock-item">
        <div className="popover-wrap">
          <div className="popover-card" style={popStyle}>
            <div className="card-header" style={{ marginBottom: 6 }}>
              <span
                className="title title-click"
                onClick={() => execAction('open-notion-cal')}
              >
                Agenda y Diario
              </span>
              <div className="hdr-actions">
                <button className="ghost" onClick={() => execAction('open-notion-cal')}>
                  Abrir
                </button>
                <button
                  className="ghost ghost-icon"
                  title="Actualizar calendario y tareas"
                  onClick={() => execAction('force-refresh calendar')}
                >
                  ↻
                </button>
              </div>
            </div>

            {(cal.events || []).length > 0 ? (
              <div>
                {cal.events.map((ev, idx) => (
                  <div
                    key={idx}
                    className="row row-click"
                    title={`${ev.calendar}: ${ev.title}`}
                    onClick={() => execAction('open-notion-cal')}
                  >
                    <div className="ev-grid">
                      <span className="ev-time">{ev.time_label}</span>
                      <span className="ev-title">{ev.title}</span>
                      <span className="ev-day">{ev.day_label}</span>
                    </div>
                  </div>
                ))}
              </div>
            ) : (
              <div className="muted" style={{ padding: '2px 0' }}>Sin eventos próximos</div>
            )}

            <div className="hairline" />

            <div className="sub-header">
              <span className="sub-title">
                Diario
                <span className="muted tabular" style={{ fontWeight: 400, marginLeft: 6 }}>
                  {tasks.open_total || 0} pendientes
                </span>
              </span>
              <button className="ghost" onClick={() => execAction('open-daily-note')}>
                + Nota
              </button>
            </div>

            {(tasks.open || []).length > 0 ? (
              <div>
                {tasks.open.slice(0, 4).map((t, idx) => (
                  <div key={idx} className="task-row">
                    <span className="task-circle">○</span>
                    <span className="task-text">{t.text}</span>
                  </div>
                ))}
              </div>
            ) : (
              <div className="muted">Sin tareas pendientes</div>
            )}
          </div>
        </div>
        <div className="dock-trigger">
          <span>Agenda</span>
          {agendaCount > 0 && <span className="dock-meta">{agendaCount}</span>}
        </div>
      </div>

      {/* 3. GEOMETRY & PHYSICS */}
      <div className="dock-item">
        <div className="popover-wrap">
          <div className="popover-card" style={popStyle}>
            <div className="card-header">
              <span className="title">Geometry & Physics</span>
              <div className="hdr-actions">
                {geom.exists && (
                  <span className="status-pill">
                    <span className={`dot ${geom.dirty > 0 ? 'dot-warn' : ''}`} />
                    {geom.dirty > 0 ? `${geom.dirty} mod` : geom.branch || 'main'}
                  </span>
                )}
                <button
                  className="ghost ghost-icon"
                  title="Actualizar Geometry & Physics"
                  onClick={() => execAction('force-refresh geometry')}
                >
                  ↻
                </button>
              </div>
            </div>

            {geom.exists ? (
              <div>
                <div className="stat-row">
                  <div>
                    <span className="stat-main">{geom.published}</span>
                    <span className="stat-unit"> de {geom.total} sesiones</span>
                  </div>
                  <span className="muted tabular">{geom.pct}%</span>
                </div>

                <div className="progress-track">
                  <div className="progress-fill" style={{ width: `${geom.pct}%` }} />
                </div>

                <div className="muted tabular">
                  {geom.tex_count} <span className="mono">.tex</span> · {geom.pdf_count} <span className="mono">.pdf</span>
                </div>

                {geom.next_session && (
                  <div>
                    <div className="hairline" />
                    <div className="next-label">Siguiente sesión</div>
                    <div className="next-title">{geom.next_session}</div>
                  </div>
                )}

                <div className="hairline" />
                {geom.last_hash && (
                  <div className="commit-line" title={geom.last_msg}>
                    <span className="mono" style={{ fontSize: 10.5 }}>{geom.last_hash}</span> · {geom.last_msg}
                    {geom.last_rel ? <span className="muted"> ({geom.last_rel})</span> : null}
                  </div>
                )}

                <div className="geom-actions">
                  <button className="ghost" onClick={() => execAction('open-geometry-nvim')}>
                    Roadmap (Neovim)
                  </button>
                  <button
                    className="ghost"
                    onClick={() => execAction(`open-repo ${sq(geom.path)}`)}
                  >
                    LazyGit
                  </button>
                </div>
              </div>
            ) : (
              <div className="muted">Repo no encontrado en ~/Documents/Geometry_and_Physics</div>
            )}
          </div>
        </div>
        <div className="dock-trigger">
          {geom.exists && geom.dirty > 0 && <span className="dot dot-warn" />}
          <span>Geometry</span>
          {geom.exists && <span className="dock-meta">{geom.published}/{geom.total}</span>}
        </div>
      </div>

      {/* 3.5 KANDLY */}
      <div className="dock-item">
        <div className="popover-wrap">
          <div className="popover-card" style={popStyle}>
            <div className="card-header" style={{ marginBottom: 6 }}>
              <div className="title-wrap">
                <span className={`dot ${kandly.online ? 'dot-live' : ''}`} />
                <span className="title">Kandly</span>
                {kandly.online && (
                  <span className="subtitle">{Math.round(kandlyWorker.rss_mb || 0)} MB</span>
                )}
              </div>
              <div className="hdr-actions">
                <button
                  className="ghost"
                  title="Recortar ecuación offline (Alt+M)"
                  onClick={() => execAction('kandly-snip')}
                >
                  Snip
                </button>
                <button
                  className="ghost ghost-icon"
                  title="Actualizar Kandly"
                  onClick={() => execAction('force-refresh kandly')}
                >
                  ↻
                </button>
              </div>
            </div>

            {kandly.online ? (
              <div>
                <div className="stat-row" style={{ marginBottom: 4 }}>
                  <div>
                    <span className="stat-main">{kandlyFsrs.due_today || 0}</span>
                    <span className="stat-unit"> pendientes FSRS</span>
                  </div>
                  <span className="muted tabular">
                    {kandlyFsrs.streak_days || 0} d · {kandlyFsrs.pending_hypercorrections || 0} HC
                  </span>
                </div>

                <div className="muted" style={{ fontSize: 11, marginBottom: 6 }}>
                  {kandlyIpad.bridge_connected
                    ? 'iPad en vivo (Apple Pencil listo)'
                    : kandlyIpad.connected_recently
                    ? `iPad activo (${kandlyIpad.last_client_ip || 'LAN'})`
                    : kandly.bonjour?.active
                    ? 'Bonjour _kandly._tcp · esperando iPad'
                    : 'Solo local (:8765)'}
                </div>

                <div className="hairline" />

                {kandlyNotebooks.length > 0 ? (
                  <div>
                    {kandlyNotebooks.slice(0, 4).map((nb, idx) => (
                      <div key={idx} className="repo-row">
                        <div className="repo-left">
                          <span className="dot" />
                          <span className="repo-name">{nb.title}</span>
                        </div>
                        <div className="hdr-actions">
                          {nb.paths?.markdown && (
                            <button
                              className="ghost"
                              onClick={() => execAction(`kandly-open-md ${sq(nb.paths.markdown)}`)}
                            >
                              MD
                            </button>
                          )}
                          {nb.paths?.pdf && (
                            <button
                              className="ghost"
                              onClick={() => execAction(`kandly-open-pdf ${sq(nb.paths.pdf)}`)}
                            >
                              PDF
                            </button>
                          )}
                        </div>
                      </div>
                    ))}
                  </div>
                ) : (
                  <div className="muted">Sin cuadernos materializados aún</div>
                )}

                <div className="hairline" />

                <div className="geom-actions">
                  <span className="muted" style={{ fontSize: 11 }}>
                    {kandlyLoaded.length > 0
                      ? `En RAM: ${kandlyLoaded.join(', ')}`
                      : 'Modelos descargados'}
                  </span>
                  <button
                    className="ghost"
                    onClick={() => execAction('kandly-unload-models')}
                  >
                    Liberar RAM
                  </button>
                </div>
              </div>
            ) : (
              <div>
                <div className="muted" style={{ marginBottom: 8 }}>
                  Worker local inactivo en 127.0.0.1:8765
                </div>
                <button
                  className="pill-primary"
                  onClick={() => execAction('kandly-start-server')}
                >
                  Iniciar daemon
                </button>
              </div>
            )}
          </div>
        </div>
        <div className="dock-trigger">
          <span
            className={`dot ${
              (kandlyFsrs.pending_hypercorrections || 0) > 0
                ? 'dot-warn'
                : kandly.online
                ? 'dot-live'
                : ''
            }`}
          />
          <span>Kandly</span>
          {kandly.online && (kandlyFsrs.due_today || 0) > 0 && (
            <span className="dock-meta">{kandlyFsrs.due_today}</span>
          )}
        </div>
      </div>

      {/* 4. GITHUB & REPOS */}
      <div className="dock-item">
        <div className="popover-wrap">
          <div className="popover-card" style={popStyle}>
            <div className="card-header" style={{ marginBottom: 6 }}>
              <div className="title-wrap">
                <span className="title">GitHub</span>
                <span className="subtitle">@{gh.user || 'AngelGab3'}</span>
              </div>
              <button
                className="ghost ghost-icon"
                title="Actualizar GitHub y repos"
                onClick={() => execAction('force-refresh github')}
              >
                ↻
              </button>
            </div>

            <div className="stat-row" style={{ marginBottom: 0 }}>
              <div>
                <span className="stat-main">{gh.total}</span>
                <span className="stat-unit"> contribuciones</span>
              </div>
              <span className="muted tabular">{gh.streak} d racha</span>
            </div>

            {weeks.length > 0 && (
              <div className="heatmap-wrap">
                <svg width={svgW} height={svgH} viewBox={`0 0 ${svgW} ${svgH}`}>
                  {weeks.map((week, wi) =>
                    week.map((count, di) => (
                      <rect
                        key={`${wi}-${di}`}
                        x={wi * (cell + gap)}
                        y={di * (cell + gap)}
                        width={cell}
                        height={cell}
                        rx={3.5}
                        ry={3.5}
                        fill={heatColor(count)}
                      />
                    ))
                  )}
                </svg>
              </div>
            )}

            <div className="hairline" style={{ marginTop: 4, marginBottom: 4 }} />

            <div>
              {repos.slice(0, 6).map((r, idx) => {
                const hasChanges = r.dirty > 0 || r.ahead > 0;
                const statusText = r.dirty > 0
                  ? `${r.dirty} mod${r.ahead > 0 ? ` ↑${r.ahead}` : ''}`
                  : r.ahead > 0
                  ? `↑${r.ahead}`
                  : r.last_rel || 'ok';
                return (
                  <div
                    key={idx}
                    className="repo-row"
                    title={`${r.name} (${r.branch}) — abrir LazyGit`}
                    onClick={() => execAction(`open-repo ${sq(r.path)}`)}
                  >
                    <div className="repo-left">
                      <span className={`dot ${hasChanges ? 'dot-warn' : ''}`} />
                      <span className="repo-name">{r.name}</span>
                    </div>
                    <span className={`repo-status ${hasChanges ? 'repo-status-active' : ''}`}>
                      {statusText}
                    </span>
                  </div>
                );
              })}
            </div>
          </div>
        </div>
        <div className="dock-trigger">
          {anyRepoDirty && <span className="dot dot-warn" />}
          <span>GitHub</span>
        </div>
      </div>

      {/* 5. DISPOSITIVOS Y SISTEMA */}
      <div className="dock-item">
        <div className="popover-wrap">
          <div className="popover-card" style={popStyle}>
            <div className="card-header" style={{ marginBottom: 6 }}>
              <span className="title">Dispositivos y Sistema</span>
              <button
                className="ghost ghost-icon"
                title="Actualizar dispositivos"
                onClick={() => execAction('force-refresh hardware')}
              >
                ↻
              </button>
            </div>

            <div
              className={`row ${net.ip ? 'row-click' : ''}`}
              title={net.ip ? 'Clic para copiar IP' : 'Sin conexión'}
              onClick={() => {
                if (net.ip) execAction(`copy-text ${sq(net.ip)}`);
              }}
            >
              <div className="hw-left">
                <span className={`dot ${net.ip ? 'dot-live' : ''}`} />
                <span className="hw-label">{net.iface || 'Red'}</span>
                <span className={`hw-val ${net.ip ? 'mono' : 'hw-val-muted'}`} style={{ fontSize: 11 }}>
                  {net.ip || 'Sin red'}
                </span>
              </div>
              {net.ip && <span className="copy-hint">Copiar</span>}
            </div>

            <div className="row">
              <div className="hw-left">
                <span className={`dot ${midiConnected ? 'dot-live' : ''}`} />
                <span className="hw-label">MIDI</span>
                <span className={`hw-val ${midiConnected ? '' : 'hw-val-muted'}`}>
                  {midiConnected ? hw.midi.join(', ') : 'Sin teclado'}
                </span>
              </div>
              {midiConnected && (
                <button
                  className="pill-primary pill-compact"
                  onClick={() => execAction('open-piano')}
                >
                  Piano
                </button>
              )}
            </div>

            <div className="row">
              <div className="hw-left">
                <span className={`dot ${serialConnected ? 'dot-live' : ''}`} />
                <span className="hw-label">Serial</span>
                <span className={`hw-val ${serialConnected ? 'mono' : 'hw-val-muted'}`}>
                  {serialConnected ? hw.serial.join(', ') : 'Sin ESP32 / Arduino'}
                </span>
              </div>
            </div>

            <div className="spark-grid">
              <div className="spark-col">
                <div className="metric-head" style={{ marginBottom: 0 }}>
                  <span>CPU</span>
                  <span>{compute.cpu_pct || 0}%</span>
                </div>
                <Sparkline values={compute.cpu_history} id="cpu" />
              </div>
              <div className="spark-col">
                <div className="metric-head" style={{ marginBottom: 0 }}>
                  <span>RAM</span>
                  <span>{compute.mem_used_gb || 0}/{compute.mem_total_gb || 8}G</span>
                </div>
                <Sparkline values={compute.mem_history} id="ram" />
              </div>
            </div>

            <div className="disk-row">
              <div className="metric-head">
                <span>Disco</span>
                <span>{disk.free_gb || 0} GB libres ({disk.pct || 0}%)</span>
              </div>
              <div className="bar-track">
                <div className="bar-fill" style={{ width: `${Math.min(100, disk.pct || 0)}%` }} />
              </div>
            </div>

            {(compute.active_tools || []).length > 0 && (
              <div className="tools-line">
                Activo: {compute.active_tools.join(' · ')}
              </div>
            )}
          </div>
        </div>
        <div className="dock-trigger">
          <span className={`dot ${hwConnected ? 'dot-live' : ''}`} />
          <span>Sistema</span>
          <span className="dock-meta">{compute.cpu_pct || 0}%</span>
        </div>
      </div>

      <span className="dock-sep" />
      <span className="dock-clock">{clock.time}</span>
      <button
        className="dock-agy-btn"
        title="Abrir Antigravity CLI (Alt+G)"
        onClick={() => execAction('open-agy')}
      >
        ✦
      </button>
    </div>
  );
};
