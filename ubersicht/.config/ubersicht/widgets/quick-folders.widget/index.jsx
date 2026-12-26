import { css, run } from 'uebersicht';

export const refreshFrequency = 60000;

export const command =
  'PATH="/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:$HOME/.local/bin:$PATH" "$HOME/Scripts/bin/sequoia-fetch" folders';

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

const sq = (s) => `'${String(s || '').replace(/'/g, "'\\''")}'`;

export const className = css`
  top: 46px;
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
    opacity: 0.78;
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
    background-color: rgba(14, 15, 20, 0.50);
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
    margin-bottom: 8px;
  }

  .title {
    font-size: 12.5px;
    font-weight: 600;
    letter-spacing: -0.015em;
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

  .row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 7px 6px;
    margin: 0 -6px;
    border-radius: 9px;
    border-bottom: 1px solid rgba(255, 255, 255, 0.06);
    cursor: pointer;
    transition: background 130ms ease;
  }

  .row:last-child {
    border-bottom: none;
    padding-bottom: 3px;
  }

  .row:hover {
    background: rgba(255, 255, 255, 0.06);
  }

  .row-left {
    display: flex;
    align-items: center;
    gap: 9px;
    min-width: 0;
    flex: 1;
  }

  .folder-icon {
    width: 15px;
    height: 15px;
    flex-shrink: 0;
    opacity: 0.72;
  }

  .folder-meta {
    min-width: 0;
    display: flex;
    flex-direction: column;
  }

  .folder-name {
    font-size: 12px;
    font-weight: 500;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .folder-parent {
    font-size: 10px;
    opacity: 0.5;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .term-btn {
    background: transparent;
    border: none;
    border-radius: 6px;
    color: inherit;
    font-family: "JetBrainsMono Nerd Font", ui-monospace, Menlo, monospace;
    font-size: 9.5px;
    font-weight: 600;
    padding: 3px 5px;
    cursor: pointer;
    opacity: 0;
    flex-shrink: 0;
    transition: opacity 130ms ease, background 130ms ease;
  }

  .row:hover .term-btn {
    opacity: 0.68;
  }

  .term-btn:hover {
    opacity: 1 !important;
    background: rgba(255, 255, 255, 0.1);
  }

  .muted {
    font-size: 11px;
    opacity: 0.56;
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

const FolderIcon = () => (
  <svg
    className="folder-icon"
    viewBox="0 0 16 16"
    fill="none"
    stroke="currentColor"
    strokeWidth="1.4"
    strokeLinecap="round"
    strokeLinejoin="round"
  >
    <path d="M1.75 4.25A1.5 1.5 0 0 1 3.25 2.75h2.9l1.35 1.5h5.25a1.5 1.5 0 0 1 1.5 1.5v5.75a1.5 1.5 0 0 1-1.5 1.5h-9.5a1.5 1.5 0 0 1-1.5-1.5v-7.25Z" />
  </svg>
);

export const render = ({ output, error, dispatch }) => {
  if (error) {
    return (
      <div className="card">
        <div className="title">Carpetas</div>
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
        <div className="title">Carpetas</div>
        <div className="muted" style={{ marginTop: 4 }}>Cargando…</div>
      </div>
    );
  }

  const theme = data.theme || {};
  const cardStyle = {
    color: '#f4f5f8',
  };
  const folders = data.folders || [];

  return (
    <div className="card" style={cardStyle}>
      <div className="header">
        <span className="title">Carpetas</span>
        <button
          className="ghost-icon reveal"
          title="Actualizar carpetas"
          onClick={() => execAction('force-refresh folders', dispatch, true)}
        >
          ↻
        </button>
      </div>

      {folders.length > 0 ? (
        <div>
          {folders.slice(0, 5).map((f, idx) => (
            <div
              key={idx}
              className="row"
              title={`${f.path} — clic para Finder`}
              onClick={() => execAction(`open-folder ${sq(f.path)}`)}
            >
              <div className="row-left">
                <FolderIcon />
                <div className="folder-meta">
                  <span className="folder-name">{f.name}</span>
                  <span className="folder-parent">{f.parent}</span>
                </div>
              </div>
              <button
                className="term-btn"
                title="Abrir en Kitty"
                onClick={(e) => {
                  e.stopPropagation();
                  execAction(`open-folder-kitty ${sq(f.path)}`);
                }}
              >
                &gt;_
              </button>
            </div>
          ))}
        </div>
      ) : (
        <div className="muted">Sin carpetas recientes</div>
      )}
    </div>
  );
};
