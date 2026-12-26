import { css, run } from 'uebersicht';

export const refreshFrequency = 15000;

export const command =
  'PATH="/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:$HOME/.local/bin:$PATH" "$HOME/Scripts/bin/sequoia-fetch" flashcards';

export const updateState = (event, previousState) => {
  if (event.type === 'SEQUOIA/DATA') {
    return { ...previousState, output: event.output, error: undefined };
  }
  if (event.error) {
    return { ...previousState, error: event.error };
  }
  if (typeof event.output === 'string') {
    return { ...previousState, output: event.output, error: undefined };
  }
  return previousState;
};

const ACTION = '"$HOME/Scripts/widgets/actions.sh"';

const execAction = (args, dispatch, shouldRefetch = false) => {
  const p = run(
    `PATH="/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:$HOME/.local/bin:$PATH" SEQUOIA_NO_REFRESH=1 ${ACTION} ${args}`
  );
  if (shouldRefetch && typeof dispatch === 'function') {
    p.then(() => run(command))
      .then((out) => {
        if (typeof out === 'string' && out.trim()) {
          dispatch({ type: 'SEQUOIA/DATA', output: out });
        }
      })
      .catch(() => {});
  }
};

export const className = css`
  top: 344px;
  right: 28px;
  width: 230px;
  font-family: -apple-system, BlinkMacSystemFont, "SF Pro Text", "SF Pro Display", system-ui, sans-serif;
  font-size: 12px;
  line-height: 1.35;
  color: #f4f5f8;
  z-index: 2;
  user-select: none;
  -webkit-font-smoothing: antialiased;
  box-sizing: border-box;

  * {
    box-sizing: border-box;
  }

  .card {
    border-radius: 16px;
    padding: 14px 15px;
    background-color: transparent;
    background-image: none;
    border: 1px solid transparent;
    box-shadow: none;
    backdrop-filter: none;
    -webkit-backdrop-filter: none;
    opacity: 0.80;
    transition:
      background-color 240ms ease,
      border-color 240ms ease,
      box-shadow 260ms ease,
      backdrop-filter 240ms ease,
      -webkit-backdrop-filter 240ms ease,
      opacity 220ms ease;
  }

  .card:hover {
    opacity: 1;
    background-color: rgba(14, 15, 20, 0.52);
    backdrop-filter: blur(38px) saturate(190%) brightness(1.06);
    -webkit-backdrop-filter: blur(38px) saturate(190%) brightness(1.06);
    border-color: rgba(255, 255, 255, 0.22);
    box-shadow:
      0 20px 50px rgba(0, 0, 0, 0.55),
      inset 0 1px 0 rgba(255, 255, 255, 0.34),
      inset 0 -1px 0 rgba(255, 255, 255, 0.10),
      inset 0 0 22px rgba(255, 255, 255, 0.06);
    background-image: linear-gradient(
      135deg,
      rgba(255, 255, 255, 0.14) 0%,
      rgba(255, 255, 255, 0.02) 48%,
      rgba(255, 255, 255, 0.07) 100%
    );
  }

  .header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    margin-bottom: 9px;
  }

  .title-wrap {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
  }

  .title {
    font-size: 12.5px;
    font-weight: 600;
    letter-spacing: -0.015em;
  }

  .dot {
    width: 6px;
    height: 6px;
    border-radius: 999px;
    flex-shrink: 0;
    background: rgba(255, 255, 255, 0.22);
  }

  .dot-live {
    background: #34d399;
  }

  .dot-warn {
    background: #fbbf24;
  }

  .hdr-right {
    display: flex;
    align-items: center;
    gap: 4px;
    flex-shrink: 0;
  }

  .streak {
    font-size: 10.5px;
    font-weight: 600;
    opacity: 0.6;
    font-variant-numeric: tabular-nums;
  }

  .reveal {
    opacity: 0;
    transition: opacity 150ms ease;
  }

  .card:hover .reveal {
    opacity: 1;
  }

  .ghost-icon {
    background: transparent;
    border: none;
    border-radius: 6px;
    color: inherit;
    font-family: inherit;
    font-size: 11px;
    padding: 2px 5px;
    cursor: pointer;
    opacity: 0.65;
    line-height: 1.2;
    transition: background 130ms ease, opacity 130ms ease;
  }

  .ghost-icon:hover {
    background: rgba(255, 255, 255, 0.09);
    opacity: 1;
  }

  .progress-head {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    margin-bottom: 5px;
    font-variant-numeric: tabular-nums;
  }

  .progress-main {
    font-size: 12px;
    font-weight: 600;
  }

  .progress-pct {
    font-size: 10.5px;
    opacity: 0.56;
  }

  .bar-track {
    width: 100%;
    height: 4px;
    border-radius: 999px;
    background: rgba(255, 255, 255, 0.1);
    overflow: hidden;
    margin-bottom: 8px;
  }

  .bar-fill {
    height: 100%;
    border-radius: 999px;
    background: #f4f5f8;
    transition: width 260ms ease;
  }

  .ratings {
    font-size: 10.5px;
    opacity: 0.62;
    font-variant-numeric: tabular-nums;
    margin-bottom: 8px;
    letter-spacing: 0.01em;
  }

  .section-label {
    font-size: 10.5px;
    font-weight: 600;
    opacity: 0.52;
    margin: 4px 0 3px;
  }

  .row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 6px 6px;
    margin: 0 -6px;
    border-radius: 9px;
    border-bottom: 1px solid rgba(255, 255, 255, 0.06);
    cursor: pointer;
    transition: background 130ms ease;
  }

  .row:last-child {
    border-bottom: none;
  }

  .row:hover {
    background: rgba(255, 255, 255, 0.06);
  }

  .row-static {
    cursor: default;
  }

  .row-static:hover {
    background: transparent;
  }

  .row-left {
    display: flex;
    align-items: center;
    gap: 7px;
    min-width: 0;
    flex: 1;
  }

  .row-meta {
    min-width: 0;
    display: flex;
    flex-direction: column;
  }

  .item-title {
    font-size: 11.5px;
    font-weight: 500;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .item-sub {
    font-size: 10px;
    opacity: 0.52;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .rating-tag {
    font-size: 9.5px;
    font-weight: 600;
    opacity: 0.62;
    flex-shrink: 0;
  }

  .empty {
    padding: 6px 0 2px;
  }

  .empty-title {
    font-size: 12px;
    font-weight: 500;
    margin-bottom: 2px;
  }

  .muted {
    font-size: 11px;
    opacity: 0.56;
  }

  .footer {
    margin-top: 10px;
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .pill-primary {
    background: #f4f5f8;
    color: #0b0c10;
    border: none;
    border-radius: 999px;
    font-family: inherit;
    font-size: 11px;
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

  .ghost-btn {
    background: rgba(255, 255, 255, 0.06);
    border: none;
    border-radius: 999px;
    color: inherit;
    font-family: inherit;
    font-size: 11px;
    font-weight: 500;
    padding: 5px 11px;
    cursor: pointer;
    line-height: 1.2;
    transition: background 140ms ease;
  }

  .ghost-btn:hover {
    background: rgba(255, 255, 255, 0.12);
  }
`;

function hexToRgba(hex, alpha) {
  const clean = (hex || '#edeef2').replace('#', '');
  if (clean.length !== 6) return `rgba(237, 238, 242, ${alpha})`;
  const r = parseInt(clean.slice(0, 2), 16);
  const g = parseInt(clean.slice(2, 4), 16);
  const b = parseInt(clean.slice(4, 6), 16);
  return `rgba(${r}, ${g}, ${b}, ${alpha})`;
}

const RATING_LABEL = {
  1: 'Otra vez',
  2: 'Difícil',
  3: 'Bien',
  4: 'Fácil',
};

export const render = ({ output, error, dispatch }) => {
  if (error) {
    return (
      <div className="card">
        <div className="title">Flashcards</div>
        <div className="muted" style={{ marginTop: 4 }}>{String(error).slice(0, 80)}</div>
      </div>
    );
  }

  let data = null;
  try {
    data = JSON.parse(output || '{}');
  } catch (e) {
    return (
      <div className="card">
        <div className="title">Flashcards</div>
        <div className="muted" style={{ marginTop: 4 }}>Cargando…</div>
      </div>
    );
  }

  const theme = data.theme || {};
  const cardStyle = {
    color: '#f4f5f8',
  };

  const online = Boolean(data.online);
  const due = Number(data.due_today || 0);
  const reviewed = Number(data.reviewed_today || 0);
  const activeTotal = Number(data.active_total || 0);
  const streak = Number(data.streak_days || 0);
  const pendingHc = Number(data.pending_hypercorrections || 0);
  const ratings = data.ratings_today || { again: 0, hard: 0, good: 0, easy: 0 };
  const dueCards = Array.isArray(data.due_cards) ? data.due_cards : [];
  const reviewedItems = Array.isArray(data.reviewed_today_items) ? data.reviewed_today_items : [];

  const totalToday = reviewed + due;
  const pct = totalToday > 0 ? Math.round((reviewed / totalToday) * 100) : 0;

  return (
    <div className="card" style={cardStyle}>
      <div className="header">
        <div className="title-wrap">
          <span
            className={`dot ${
              pendingHc > 0 ? 'dot-warn' : online ? 'dot-live' : ''
            }`}
          />
          <span className="title">Flashcards</span>
        </div>
        <div className="hdr-right">
          {online && streak > 0 && <span className="streak">{streak}d</span>}
          <button
            className="ghost-icon reveal"
            title="Actualizar flashcards"
            onClick={() => execAction('force-refresh flashcards', dispatch, true)}
          >
            ↻
          </button>
        </div>
      </div>

      {!online ? (
        <div>
          <div className="muted">Kandly inactivo</div>
          <div className="footer">
            <button
              className="pill-primary"
              onClick={() => execAction('kandly-start-server', dispatch, true)}
            >
              Iniciar
            </button>
          </div>
        </div>
      ) : (
        <div>
          <div className="progress-head">
            <span className="progress-main">
              {totalToday > 0 ? `${reviewed} de ${totalToday} hoy` : '0 de 0 hoy'}
            </span>
            {totalToday > 0 && <span className="progress-pct">{pct}%</span>}
          </div>
          <div className="bar-track">
            <div className="bar-fill" style={{ width: `${pct}%` }} />
          </div>

          {reviewed > 0 && (
            <div
              className="ratings"
              title="Calificaciones de hoy: Otra vez · Difícil · Bien · Fácil"
            >
              {`O:${ratings.again || 0} · D:${ratings.hard || 0} · B:${ratings.good || 0} · F:${ratings.easy || 0}`}
            </div>
          )}

          {dueCards.length > 0 ? (
            <div>
              {dueCards.slice(0, 4).map((c, idx) => (
                <div
                  key={c.id || idx}
                  className="row"
                  title="Repasar en el navegador"
                  onClick={() => execAction('kandly-open-session')}
                >
                  <div className="row-left">
                    <span className={`dot ${c.is_hypercorrection ? 'dot-warn' : ''}`} />
                    <div className="row-meta">
                      <span className="item-title">{c.title}</span>
                      {(c.subject_area || c.notebook_title) && (
                        <span className="item-sub">
                          {c.subject_area || c.notebook_title}
                        </span>
                      )}
                    </div>
                  </div>
                </div>
              ))}
            </div>
          ) : reviewedItems.length > 0 ? (
            <div>
              <div className="section-label">Completado hoy</div>
              {reviewedItems.slice(0, 3).map((item, idx) => (
                <div key={`${item.card_id}-${idx}`} className="row row-static">
                  <div className="row-left">
                    <span className="dot dot-live" />
                    <span className="item-title">{item.title}</span>
                  </div>
                  <span className="rating-tag">
                    {RATING_LABEL[item.rating] || 'Bien'}
                  </span>
                </div>
              ))}
            </div>
          ) : activeTotal > 0 ? (
            <div className="empty">
              <div className="muted">{`Todo al día · ${activeTotal} activas`}</div>
            </div>
          ) : (
            <div className="empty">
              <div className="empty-title">Sin flashcards hoy</div>
              <div className="muted">Crea tarjetas desde tus cuadernos.</div>
            </div>
          )}

          <div className="footer">
            {due > 0 ? (
              <button
                className="pill-primary"
                onClick={() => execAction('kandly-open-session')}
              >
                Repasar ahora
              </button>
            ) : activeTotal === 0 ? (
              <button
                className="ghost-btn"
                onClick={() => execAction('kandly-open-notebooks')}
              >
                Ir a Cuadernos
              </button>
            ) : (
              <button
                className="ghost-btn"
                onClick={() => execAction('kandly-open-web')}
              >
                Abrir Kandly
              </button>
            )}
          </div>
        </div>
      )}
    </div>
  );
};
