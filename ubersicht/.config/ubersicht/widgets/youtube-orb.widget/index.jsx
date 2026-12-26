import { React, css, run } from 'uebersicht';

const { useState, useEffect, useRef, useCallback } = React;

const DAEMON_URL = 'http://127.0.0.1:8767';
const ACTION = '"$HOME/Scripts/widgets/actions.sh"';

const STAGE = 210;
const CX = 105;
const CY = 105;
const BASE_R = 75; // 150px diameter
const INNER_R = 66;
const MIN_R = 62;
const MAX_R = 99;
const N_PTS = 12;

export const refreshFrequency = 15000;

export const command = 'cat "$HOME/.cache/wal/colors-ubersicht.json" 2>/dev/null || echo "{}"';

const execAction = (args) => {
  run(`PATH="/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:$HOME/.local/bin:$PATH" ${ACTION} ${args}`);
};

const sq = (s) => `'${String(s || '').replace(/'/g, "'\\''")}'`;

const apiPost = (path, body) => {
  return fetch(`${DAEMON_URL}${path}`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(body || {}),
  }).catch(() => {});
};

function hexToRgba(hex, alpha) {
  const clean = String(hex || '#edeef2').replace('#', '');
  if (clean.length !== 6) return `rgba(237, 238, 242, ${alpha})`;
  const r = parseInt(clean.slice(0, 2), 16);
  const g = parseInt(clean.slice(2, 4), 16);
  const b = parseInt(clean.slice(4, 6), 16);
  return `rgba(${r}, ${g}, ${b}, ${alpha})`;
}

function formatTime(sec) {
  const s = Math.max(0, Math.floor(Number(sec) || 0));
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const r = s % 60;
  const pad = (n) => (n < 10 ? `0${n}` : `${n}`);
  return h > 0 ? `${h}:${pad(m)}:${pad(r)}` : `${m}:${pad(r)}`;
}

// Closed Catmull-Rom spline -> cubic Bezier SVG path
function buildBlobPath(points) {
  const n = points.length;
  if (n < 3) return '';
  let d = `M ${points[0].x.toFixed(2)} ${points[0].y.toFixed(2)}`;
  for (let i = 0; i < n; i++) {
    const p0 = points[(i - 1 + n) % n];
    const p1 = points[i];
    const p2 = points[(i + 1) % n];
    const p3 = points[(i + 2) % n];
    const cp1x = p1.x + (p2.x - p0.x) / 6;
    const cp1y = p1.y + (p2.y - p0.y) / 6;
    const cp2x = p2.x - (p3.x - p1.x) / 6;
    const cp2y = p2.y - (p3.y - p1.y) / 6;
    d += ` C ${cp1x.toFixed(2)} ${cp1y.toFixed(2)}, ${cp2x.toFixed(2)} ${cp2y.toFixed(2)}, ${p2.x.toFixed(2)} ${p2.y.toFixed(2)}`;
  }
  return `${d} Z`;
}

function circlePoints(radius) {
  const pts = [];
  for (let i = 0; i < N_PTS; i++) {
    const a = (i / N_PTS) * Math.PI * 2 - Math.PI / 2;
    pts.push({
      x: CX + Math.cos(a) * radius,
      y: CY + Math.sin(a) * radius,
    });
  }
  return pts;
}

const REST_OUTER_PATH = buildBlobPath(circlePoints(BASE_R));
const REST_INNER_PATH = buildBlobPath(circlePoints(INNER_R));

export const className = css`
  top: 18px;
  left: 18px;
  width: 540px;
  height: 360px;
  font-family: -apple-system, BlinkMacSystemFont, "SF Pro Text", "SF Pro Display", system-ui, sans-serif;
  font-size: 12px;
  line-height: 1.35;
  color: #f4f5f8;
  z-index: 6;
  user-select: none;
  pointer-events: none;
  overflow: visible;
  -webkit-font-smoothing: antialiased;
  box-sizing: border-box;

  * {
    box-sizing: border-box;
  }

  .stage {
    position: relative;
    width: ${STAGE}px;
    height: ${STAGE}px;
    overflow: visible;
  }

  .orb-glass {
    position: absolute;
    top: 0;
    left: 0;
    width: ${STAGE}px;
    height: ${STAGE}px;
    backdrop-filter: blur(36px) saturate(195%) brightness(1.08);
    -webkit-backdrop-filter: blur(36px) saturate(195%) brightness(1.08);
    pointer-events: none;
    will-change: clip-path;
  }

  .orb-svg {
    position: absolute;
    top: 0;
    left: 0;
    width: ${STAGE}px;
    height: ${STAGE}px;
    overflow: visible;
    pointer-events: none;
    filter: drop-shadow(0 12px 28px rgba(0, 0, 0, 0.14));
  }

  .orb-hit {
    position: absolute;
    top: ${CY - BASE_R}px;
    left: ${CX - BASE_R}px;
    width: ${BASE_R * 2}px;
    height: ${BASE_R * 2}px;
    border-radius: 50%;
    pointer-events: auto;
    cursor: pointer;
    display: flex;
    align-items: center;
    justify-content: center;
    flex-direction: column;
    transition: transform 180ms ease;
  }

  .orb-hit:active {
    transform: scale(0.97);
  }

  .orb-center {
    display: flex;
    align-items: center;
    justify-content: center;
    width: 44px;
    height: 44px;
    border-radius: 999px;
    transition: opacity 180ms ease, transform 180ms ease, background 180ms ease;
  }

  .orb-center-hidden {
    opacity: 0;
    transform: scale(0.9);
  }

  .orb-hit:hover .orb-center-hidden {
    opacity: 0.92;
    transform: scale(1);
    background: rgba(255, 255, 255, 0.16);
  }

  .orb-center-visible {
    opacity: 0.72;
  }

  .orb-hit:hover .orb-center-visible {
    opacity: 1;
    background: rgba(255, 255, 255, 0.28);
  }

  .orb-mini-label {
    position: absolute;
    bottom: 24px;
    left: 16px;
    right: 16px;
    text-align: center;
    font-size: 9.5px;
    font-weight: 600;
    letter-spacing: 0.02em;
    opacity: 0.55;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    pointer-events: none;
  }

  .bridge {
    position: absolute;
    top: 15px;
    left: 165px;
    width: 36px;
    height: 180px;
    pointer-events: none;
  }

  .bridge-active {
    pointer-events: auto;
  }

  .panel {
    position: absolute;
    top: 14px;
    left: 196px;
    width: 296px;
    border-radius: 16px;
    padding: 13px 14px;
    backdrop-filter: blur(38px) saturate(190%) brightness(1.06);
    -webkit-backdrop-filter: blur(38px) saturate(190%) brightness(1.06);
    border: 1px solid rgba(255, 255, 255, 0.22);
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
    pointer-events: none;
    opacity: 0;
    transform: translateX(-8px) scale(0.98);
    transition: opacity 170ms ease, transform 170ms ease;
  }

  .panel-open {
    pointer-events: auto;
    opacity: 1;
    transform: translateX(0) scale(1);
  }

  .p-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    margin-bottom: 9px;
  }

  .p-title-wrap {
    display: flex;
    align-items: center;
    gap: 7px;
    min-width: 0;
  }

  .p-title {
    font-size: 12.5px;
    font-weight: 600;
    letter-spacing: -0.015em;
  }

  .dot {
    width: 6.5px;
    height: 6.5px;
    border-radius: 999px;
    flex-shrink: 0;
    background: rgba(255, 255, 255, 0.22);
  }

  .dot-live {
    background: #2e7d5b;
    box-shadow: 0 0 0 2px rgba(46, 125, 91, 0.16);
  }

  .dot-warn {
    background: #b07219;
    box-shadow: 0 0 0 2px rgba(176, 114, 25, 0.16);
  }

  .dot-err {
    background: #b33a3a;
  }

  .p-hdr-actions {
    display: flex;
    align-items: center;
    gap: 2px;
  }

  .ghost-btn {
    background: transparent;
    border: none;
    border-radius: 6px;
    color: inherit;
    font-family: inherit;
    font-size: 11px;
    padding: 3px 6px;
    cursor: pointer;
    opacity: 0.65;
    line-height: 1.2;
    transition: background 130ms ease, opacity 130ms ease;
  }

  .ghost-btn:hover {
    background: rgba(255, 255, 255, 0.09);
    opacity: 1;
  }

  .search-bar {
    width: 100%;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 7px 10px;
    border-radius: 10px;
    border: 1px solid rgba(255, 255, 255, 0.1);
    background: rgba(255, 255, 255, 0.08);
    color: inherit;
    font-family: inherit;
    font-size: 11.5px;
    cursor: pointer;
    text-align: left;
    transition: background 140ms ease, border-color 140ms ease;
  }

  .search-bar:hover {
    background: rgba(255, 255, 255, 0.14);
    border-color: rgba(255, 255, 255, 0.18);
  }

  .search-left {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
    opacity: 0.72;
  }

  .kbd {
    font-family: "JetBrainsMono Nerd Font", ui-monospace, Menlo, monospace;
    font-size: 9.5px;
    font-weight: 600;
    padding: 1.5px 5px;
    border-radius: 5px;
    background: rgba(255, 255, 255, 0.07);
    opacity: 0.65;
    flex-shrink: 0;
  }

  .now-playing {
    margin-top: 11px;
    padding-top: 10px;
    border-top: 1px solid rgba(255, 255, 255, 0.08);
  }

  .np-title {
    font-size: 12px;
    font-weight: 600;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    letter-spacing: -0.01em;
  }

  .np-channel {
    font-size: 10.5px;
    opacity: 0.56;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    margin-top: 1px;
  }

  .prog-wrap {
    margin-top: 8px;
  }

  .prog-track {
    position: relative;
    width: 100%;
    height: 10px;
    display: flex;
    align-items: center;
    cursor: pointer;
  }

  .prog-track-live {
    cursor: default;
  }

  .prog-bg {
    width: 100%;
    height: 3.5px;
    border-radius: 999px;
    background: rgba(255, 255, 255, 0.13);
    overflow: hidden;
  }

  .prog-fill {
    height: 100%;
    border-radius: 999px;
    background: currentColor;
    opacity: 0.72;
    transition: width 120ms linear;
  }

  .prog-times {
    display: flex;
    align-items: center;
    justify-content: space-between;
    font-size: 9.5px;
    opacity: 0.52;
    font-variant-numeric: tabular-nums;
    margin-top: 1px;
  }

  .live-pill {
    font-size: 9px;
    font-weight: 700;
    letter-spacing: 0.04em;
    padding: 1px 5px;
    border-radius: 999px;
    background: rgba(179, 58, 58, 0.14);
    color: #f87171;
  }

  .controls {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    margin-top: 8px;
  }

  .ctrl-group {
    display: flex;
    align-items: center;
    gap: 4px;
  }

  .ctrl-btn {
    background: rgba(255, 255, 255, 0.06);
    border: none;
    border-radius: 8px;
    color: inherit;
    font-family: inherit;
    font-size: 10.5px;
    font-weight: 600;
    padding: 5px 8px;
    cursor: pointer;
    line-height: 1;
    transition: background 130ms ease, transform 100ms ease;
  }

  .ctrl-btn:hover {
    background: rgba(255, 255, 255, 0.13);
  }

  .ctrl-btn:active {
    transform: scale(0.95);
  }

  .ctrl-play {
    padding: 5px 11px;
    background: rgba(255, 255, 255, 0.12);
  }

  .ctrl-play:hover {
    background: rgba(255, 255, 255, 0.2);
  }

  .vol-wrap {
    display: flex;
    align-items: center;
    gap: 3px;
    flex: 1;
    justify-content: flex-end;
  }

  .vol-btn {
    background: transparent;
    border: none;
    border-radius: 5px;
    color: inherit;
    font-size: 11.5px;
    font-weight: 600;
    padding: 2px 4px;
    cursor: pointer;
    opacity: 0.6;
    line-height: 1;
  }

  .vol-btn:hover {
    background: rgba(255, 255, 255, 0.09);
    opacity: 1;
  }

  .vol-bar {
    width: 48px;
    height: 12px;
    display: flex;
    align-items: center;
    cursor: pointer;
  }

  .vol-bg {
    width: 100%;
    height: 3.5px;
    border-radius: 999px;
    background: rgba(255, 255, 255, 0.14);
    overflow: hidden;
  }

  .vol-fill {
    height: 100%;
    border-radius: 999px;
    background: currentColor;
    opacity: 0.65;
  }

  .results {
    margin-top: 10px;
    padding-top: 8px;
    border-top: 1px solid rgba(255, 255, 255, 0.08);
  }

  .res-heading {
    font-size: 9.5px;
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.04em;
    opacity: 0.45;
    margin-bottom: 4px;
  }

  .res-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 6px 7px;
    margin: 0 -7px;
    border-radius: 8px;
    cursor: pointer;
    transition: background 130ms ease;
  }

  .res-row:hover {
    background: rgba(255, 255, 255, 0.07);
  }

  .res-row-active {
    background: rgba(255, 255, 255, 0.09);
  }

  .res-meta {
    min-width: 0;
    display: flex;
    flex-direction: column;
  }

  .res-title {
    font-size: 11.2px;
    font-weight: 500;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .res-sub {
    font-size: 9.8px;
    opacity: 0.52;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .res-dur {
    font-size: 9.8px;
    opacity: 0.5;
    font-variant-numeric: tabular-nums;
    flex-shrink: 0;
  }

  .np-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .np-meta {
    min-width: 0;
    flex: 1;
  }

  .add-btn {
    background: rgba(255, 255, 255, 0.07);
    border: none;
    border-radius: 6px;
    color: inherit;
    font-family: inherit;
    font-size: 11px;
    font-weight: 700;
    width: 21px;
    height: 21px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    cursor: pointer;
    flex-shrink: 0;
    opacity: 0.72;
    line-height: 1;
    transition: background 120ms ease, opacity 120ms ease;
  }

  .add-btn:hover {
    background: rgba(255, 255, 255, 0.16);
    opacity: 1;
  }

  .add-btn-done {
    background: rgba(46, 125, 91, 0.16);
    color: #6ee7b7;
    opacity: 0.95;
  }

  .tab-bar {
    display: flex;
    align-items: center;
    gap: 4px;
    padding: 3px;
    border-radius: 9px;
    background: rgba(255, 255, 255, 0.06);
    margin-bottom: 6px;
  }

  .tab-btn {
    flex: 1;
    border: none;
    background: transparent;
    color: inherit;
    font-family: inherit;
    font-size: 10px;
    font-weight: 600;
    padding: 4px 6px;
    border-radius: 6.5px;
    cursor: pointer;
    opacity: 0.62;
    transition: background 120ms ease, opacity 120ms ease;
  }

  .tab-btn:hover {
    opacity: 0.88;
  }

  .tab-btn-active {
    background: rgba(255, 255, 255, 0.18);
    box-shadow: 0 1px 3px rgba(0, 0, 0, 0.25);
    opacity: 1;
  }

  .pl-toolbar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    margin-bottom: 5px;
  }

  .pl-modes {
    display: flex;
    align-items: center;
    gap: 4px;
  }

  .pl-mode-btn {
    background: rgba(255, 255, 255, 0.06);
    border: none;
    border-radius: 6px;
    color: inherit;
    font-family: inherit;
    font-size: 9.8px;
    font-weight: 600;
    padding: 2.5px 7px;
    cursor: pointer;
    opacity: 0.68;
    transition: background 120ms ease, opacity 120ms ease;
  }

  .pl-mode-btn:hover {
    background: rgba(255, 255, 255, 0.13);
    opacity: 1;
  }

  .pl-mode-active {
    background: #f4f5f8;
    color: #0b0c10;
    opacity: 1;
  }

  .pl-mode-active:hover {
    background: #1d1e24;
  }

  .pl-list {
    max-height: 158px;
    overflow-y: auto;
    margin: 0 -7px;
    padding: 0 7px;
  }

  .pl-list::-webkit-scrollbar {
    width: 3px;
  }

  .pl-list::-webkit-scrollbar-thumb {
    background: rgba(255, 255, 255, 0.18);
    border-radius: 999px;
  }

  .pl-idx {
    font-size: 9.5px;
    opacity: 0.44;
    width: 14px;
    flex-shrink: 0;
    font-variant-numeric: tabular-nums;
    text-align: right;
  }

  .pl-row-left {
    display: flex;
    align-items: center;
    gap: 7px;
    min-width: 0;
    flex: 1;
  }

  .pl-row-right {
    display: flex;
    align-items: center;
    gap: 4px;
    flex-shrink: 0;
  }

  .pl-actions {
    display: none;
    align-items: center;
    gap: 1px;
  }

  .res-row:hover .pl-actions {
    display: inline-flex;
  }

  .res-row:hover .pl-dur-hide {
    display: none;
  }

  .pl-act-btn {
    background: transparent;
    border: none;
    border-radius: 4px;
    color: inherit;
    font-size: 10px;
    padding: 1px 4px;
    cursor: pointer;
    opacity: 0.65;
    line-height: 1.2;
  }

  .pl-act-btn:hover {
    background: rgba(255, 255, 255, 0.12);
    opacity: 1;
  }

  .pl-empty {
    font-size: 10.5px;
    opacity: 0.54;
    text-align: center;
    padding: 10px 6px;
  }

  .err-line {
    margin-top: 8px;
    font-size: 10.5px;
    color: #f87171;
    background: rgba(179, 58, 58, 0.09);
    padding: 5px 8px;
    border-radius: 8px;
    word-break: break-word;
  }
`;

const WaveGlyph = () => (
  <svg width="20" height="20" viewBox="0 0 20 20" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round">
    <path d="M4 10v0.01" />
    <path d="M7.5 6.5v7" />
    <path d="M11 4.5v11" />
    <path d="M14.5 7.5v5" />
    <path d="M17.5 10v0.01" />
  </svg>
);

const PlayGlyph = () => (
  <svg width="16" height="16" viewBox="0 0 16 16" fill="currentColor">
    <path d="M4.5 3.1a.6.6 0 0 1 .92-.5l7.4 4.9a.6.6 0 0 1 0 1l-7.4 4.9a.6.6 0 0 1-.92-.5V3.1Z" />
  </svg>
);

const PauseGlyph = () => (
  <svg width="16" height="16" viewBox="0 0 16 16" fill="currentColor">
    <rect x="4" y="3" width="2.8" height="10" rx="1" />
    <rect x="9.2" y="3" width="2.8" height="10" rx="1" />
  </svg>
);

const SearchGlyph = () => (
  <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round">
    <circle cx="7" cy="7" r="4.5" />
    <path d="M10.5 10.5L13.8 13.8" />
  </svg>
);

const YouTubeOrbWidget = ({ output }) => {
  let theme = {};
  try {
    theme = JSON.parse(output || '{}') || {};
  } catch (e) {
    theme = {};
  }

  const bgHex = theme.background || '#edeef2';
  const fgHex = theme.foreground || '#282930';
  const c4Hex = theme.color4 || '#5f6370';

  const [state, setState] = useState({
    status: 'idle',
    searching: false,
    track: null,
    position: 0,
    duration: 0,
    is_live: false,
    volume: 80,
    results: [],
    playlist: [],
    playlist_index: -1,
    loop: false,
    shuffle: false,
    error: null,
    search_seq: 0,
  });
  const [hovered, setHovered] = useState(false);
  const [pinned, setPinned] = useState(false);
  const [tab, setTab] = useState('results');

  const glassRef = useRef(null);
  const outerPathRef = useRef(null);
  const innerPathRef = useRef(null);
  const highlightRef = useRef(null);
  const progFillRef = useRef(null);
  const posTextRef = useRef(null);
  const searchBtnRef = useRef(null);

  const rafRef = useRef(null);
  const statusRef = useRef('idle');
  const searchingRef = useRef(false);
  const durationRef = useRef(0);
  const isLiveRef = useRef(false);
  const initSeqSeenRef = useRef(false);
  const lastSeqRef = useRef(0);

  const vizRef = useRef({
    target: new Array(N_PTS).fill(0),
    smooth: new Array(N_PTS).fill(0),
    tBass: 0,
    tMid: 0,
    tTreble: 0,
    tEnergy: 0,
    sBass: 0,
    sMid: 0,
    sTreble: 0,
    sEnergy: 0,
    phase: 0,
  });

  const applyRestPaths = useCallback(() => {
    if (glassRef.current) {
      glassRef.current.style.clipPath = `path('${REST_OUTER_PATH}')`;
      glassRef.current.style.webkitClipPath = `path('${REST_OUTER_PATH}')`;
    }
    if (outerPathRef.current) outerPathRef.current.setAttribute('d', REST_OUTER_PATH);
    if (innerPathRef.current) innerPathRef.current.setAttribute('d', REST_INNER_PATH);
    if (highlightRef.current) highlightRef.current.setAttribute('transform', 'scale(1)');
  }, []);

  const ensureLoopRef = useRef(null);

  const stepFrame = useCallback(() => {
    const v = vizRef.current;
    const st = statusRef.current;
    const isPlaying = st === 'playing';
    const isBusy = st === 'loading' || searchingRef.current;

    v.phase += isPlaying ? 0.045 : 0.025;

    let maxSmooth = 0;
    for (let i = 0; i < N_PTS; i++) {
      const tgt = isPlaying ? (v.target[i] || 0) : 0;
      const cur = v.smooth[i];
      const alpha = tgt > cur ? 0.36 : 0.13;
      const next = cur + (tgt - cur) * alpha;
      v.smooth[i] = next < 0.0005 ? 0 : next;
      if (v.smooth[i] > maxSmooth) maxSmooth = v.smooth[i];
    }

    const tb = isPlaying ? v.tBass : 0;
    const tm = isPlaying ? v.tMid : 0;
    const tt = isPlaying ? v.tTreble : 0;
    const te = isPlaying ? v.tEnergy : 0;

    v.sBass += (tb - v.sBass) * (tb > v.sBass ? 0.36 : 0.13);
    v.sMid += (tm - v.sMid) * (tm > v.sMid ? 0.34 : 0.13);
    v.sTreble += (tt - v.sTreble) * (tt > v.sTreble ? 0.36 : 0.13);
    v.sEnergy += (te - v.sEnergy) * (te > v.sEnergy ? 0.34 : 0.12);

    if (!isPlaying && !isBusy && maxSmooth < 0.002 && v.sEnergy < 0.002 && v.sBass < 0.002) {
      applyRestPaths();
      rafRef.current = null;
      return;
    }

    const outerPts = [];
    const innerPts = [];
    const ph = v.phase;

    for (let i = 0; i < N_PTS; i++) {
      const angle = (i / N_PTS) * Math.PI * 2 - Math.PI / 2;
      const bandVal = v.smooth[i];
      const neighbor = (v.smooth[(i - 1 + N_PTS) % N_PTS] + v.smooth[(i + 1) % N_PTS]) * 0.5;
      const organic = bandVal * 0.72 + neighbor * 0.28;

      let rOuter;
      let rInner;
      if (isPlaying || maxSmooth >= 0.002) {
        const bassPulse = v.sBass * 9.5;
        const lobe = organic * 14.5;
        const drift =
          (Math.sin(angle * 3 + ph * 1.1) * (1.4 + v.sMid * 4.2) +
            Math.cos(angle * 5 - ph * 1.6) * (0.7 + v.sTreble * 3.0)) *
          Math.min(1, 0.25 + v.sEnergy * 1.1);
        rOuter = Math.max(MIN_R, Math.min(MAX_R, BASE_R + bassPulse + lobe + drift - 3.5));

        const innerBand = v.smooth[(i + 4) % N_PTS];
        const innerDrift =
          Math.sin(angle * 4 - ph * 1.45) * (1.0 + v.sMid * 3.4) +
          Math.cos(angle * 6 + ph * 2.0) * (0.6 + v.sTreble * 2.8);
        rInner = Math.max(
          MIN_R - 10,
          Math.min(MAX_R - 8, INNER_R + v.sBass * 5.2 + innerBand * 11.0 + innerDrift - 2.0)
        );
      } else {
        // Gentle breathing pulse while loading or searching
        const breathe = Math.sin(ph * 1.6) * 2.8;
        const wobble = Math.sin(angle * 3 + ph) * 1.1;
        rOuter = BASE_R + breathe + wobble;
        rInner = INNER_R + breathe * 0.7 - wobble;
      }

      outerPts.push({ x: CX + Math.cos(angle) * rOuter, y: CY + Math.sin(angle) * rOuter });
      innerPts.push({ x: CX + Math.cos(angle) * rInner, y: CY + Math.sin(angle) * rInner });
    }

    const outerD = buildBlobPath(outerPts);
    const innerD = buildBlobPath(innerPts);

    if (glassRef.current) {
      glassRef.current.style.clipPath = `path('${outerD}')`;
      glassRef.current.style.webkitClipPath = `path('${outerD}')`;
    }
    if (outerPathRef.current) outerPathRef.current.setAttribute('d', outerD);
    if (innerPathRef.current) innerPathRef.current.setAttribute('d', innerD);
    if (highlightRef.current) {
      const hs = 1 + v.sBass * 0.09 + (isBusy && !isPlaying ? Math.sin(ph * 1.6) * 0.025 : 0);
      highlightRef.current.setAttribute(
        'transform',
        `translate(${CX} ${CY}) scale(${hs.toFixed(4)}) translate(${-CX} ${-CY})`
      );
    }

    rafRef.current = window.requestAnimationFrame(stepFrame);
  }, [applyRestPaths]);

  const ensureLoop = useCallback(() => {
    if (rafRef.current === null) {
      rafRef.current = window.requestAnimationFrame(stepFrame);
    }
  }, [stepFrame]);

  ensureLoopRef.current = ensureLoop;

  const applyFullState = useCallback((next) => {
    if (!next || typeof next !== 'object') return;
    statusRef.current = next.status || 'idle';
    searchingRef.current = Boolean(next.searching);
    durationRef.current = Number(next.duration) || 0;
    isLiveRef.current = Boolean(next.is_live);

    const v = vizRef.current;
    if (Array.isArray(next.bands) && next.bands.length === N_PTS) {
      for (let i = 0; i < N_PTS; i++) v.target[i] = Number(next.bands[i]) || 0;
    } else if (next.status !== 'playing') {
      for (let i = 0; i < N_PTS; i++) v.target[i] = 0;
    }
    v.tBass = Number(next.bass) || 0;
    v.tMid = Number(next.mid) || 0;
    v.tTreble = Number(next.treble) || 0;
    v.tEnergy = Number(next.energy) || 0;

    const seq = Number(next.search_seq) || 0;
    if (!initSeqSeenRef.current) {
      initSeqSeenRef.current = true;
      lastSeqRef.current = seq;
      const initRes = Array.isArray(next.results) ? next.results : [];
      const initPl = Array.isArray(next.playlist) ? next.playlist : [];
      if (initRes.length === 0 && initPl.length > 0) setTab('playlist');
    } else if (seq > lastSeqRef.current) {
      lastSeqRef.current = seq;
      setPinned(true);
      setTab('results');
    }

    setState(next);

    if (
      next.status === 'playing' ||
      next.status === 'loading' ||
      next.searching ||
      v.sEnergy >= 0.002
    ) {
      if (ensureLoopRef.current) ensureLoopRef.current();
    }
  }, []);

  useEffect(() => {
    let alive = true;
    let es = null;
    let retryTimer = null;
    let retryDelay = 1000;
    let ensuredOnce = false;

    applyRestPaths();

    const connect = () => {
      if (!alive) return;
      try {
        es = new EventSource(`${DAEMON_URL}/api/events`);
      } catch (e) {
        scheduleRetry();
        return;
      }

      es.addEventListener('state', (ev) => {
        retryDelay = 1000;
        try {
          const data = JSON.parse(ev.data);
          if (alive) applyFullState(data);
        } catch (err) {}
      });

      es.addEventListener('viz', (ev) => {
        if (!alive) return;
        try {
          const d = JSON.parse(ev.data);
          const v = vizRef.current;
          if (Array.isArray(d.b) && d.b.length === N_PTS) {
            for (let i = 0; i < N_PTS; i++) v.target[i] = Number(d.b[i]) || 0;
          }
          v.tBass = Number(d.ba) || 0;
          v.tMid = Number(d.mi) || 0;
          v.tTreble = Number(d.tr) || 0;
          v.tEnergy = Number(d.e) || 0;

          if (typeof d.p === 'number') {
            if (posTextRef.current) posTextRef.current.textContent = formatTime(d.p);
            if (progFillRef.current && durationRef.current > 0 && !isLiveRef.current) {
              const pct = Math.max(0, Math.min(100, (d.p / durationRef.current) * 100));
              progFillRef.current.style.width = `${pct.toFixed(2)}%`;
            }
          }

          if (ensureLoopRef.current) ensureLoopRef.current();
        } catch (err) {}
      });

      es.onerror = () => {
        if (es) {
          es.close();
          es = null;
        }
        if (!ensuredOnce) {
          ensuredOnce = true;
          execAction('yt-ensure');
        }
        scheduleRetry();
      };
    };

    const scheduleRetry = () => {
      if (!alive || retryTimer) return;
      retryTimer = window.setTimeout(() => {
        retryTimer = null;
        retryDelay = Math.min(5000, Math.round(retryDelay * 1.8));
        connect();
      }, retryDelay);
    };

    connect();

    return () => {
      alive = false;
      if (retryTimer) window.clearTimeout(retryTimer);
      if (es) es.close();
      if (rafRef.current !== null) {
        window.cancelAnimationFrame(rafRef.current);
        rafRef.current = null;
      }
    };
  }, [applyFullState, applyRestPaths]);

  const openInlineSearch = () => {
    const wasOpen = hovered || pinned;
    setPinned(true);
    const launch = () => {
      if (!searchBtnRef.current) return;
      const r = searchBtnRef.current.getBoundingClientRect();
      if (!r || r.width < 10) return;
      execAction(
        `yt-search-inline ${Math.round(r.left)} ${Math.round(r.top)} ${Math.round(r.width)} ${Math.round(r.height)} ${sq(bgHex)} ${sq(fgHex)}`
      );
    };
    if (wasOpen) {
      window.requestAnimationFrame(launch);
    } else {
      window.setTimeout(launch, 190);
    }
  };

  const handleOrbClick = () => {
    if (state.status === 'playing' || state.status === 'paused' || state.track) {
      apiPost('/api/toggle', {});
    } else {
      openInlineSearch();
    }
  };

  const handlePlayItem = (item) => {
    setPinned(false);
    apiPost('/api/play', {
      id: item.id,
      url: item.url,
      title: item.title,
      channel: item.channel,
      duration: item.duration,
    });
  };

  const handleSeekClick = (e) => {
    if (state.is_live || !state.duration) return;
    const rect = e.currentTarget.getBoundingClientRect();
    const pct = Math.max(0, Math.min(1, (e.clientX - rect.left) / rect.width));
    apiPost('/api/seek', { position: pct * state.duration });
  };

  const handleVolClick = (e) => {
    const rect = e.currentTarget.getBoundingClientRect();
    const pct = Math.max(0, Math.min(1, (e.clientX - rect.left) / rect.width));
    apiPost('/api/volume', { volume: Math.round(pct * 100) });
  };

  const panelOpen = hovered || pinned;
  const isPlaying = state.status === 'playing';
  const isPaused = state.status === 'paused';
  const isBusy = state.status === 'loading' || Boolean(state.searching);

  let dotCls = 'dot';
  if (state.status === 'error') dotCls = 'dot dot-err';
  else if (isBusy) dotCls = 'dot dot-warn';
  else if (isPlaying) dotCls = 'dot dot-live';

  const track = state.track;
  const results = Array.isArray(state.results) ? state.results.slice(0, 3) : [];
  const playlist = Array.isArray(state.playlist) ? state.playlist : [];
  const plIndex = typeof state.playlist_index === 'number' ? state.playlist_index : -1;
  const loopOn = Boolean(state.loop);
  const shuffleOn = Boolean(state.shuffle);
  const isInPlaylist = (item) => {
    if (!item) return false;
    return playlist.some(
      (p) => (item.id && p.id === item.id) || (item.url && p.url === item.url)
    );
  };
  const showTabs = results.length > 0 || playlist.length > 0;
  const activeTab =
    tab === 'results' && results.length === 0 && playlist.length > 0
      ? 'playlist'
      : tab === 'playlist' && playlist.length === 0 && results.length > 0
      ? 'results'
      : tab;
  const pct =
    !state.is_live && state.duration > 0
      ? Math.max(0, Math.min(100, (Number(state.position || 0) / state.duration) * 100))
      : 0;

  const orbGlassStyle = {
    backgroundColor: 'rgba(18, 20, 26, 0.34)',
  };

  const panelStyle = {
    backgroundColor: 'rgba(12, 13, 18, 0.58)',
    color: '#f4f5f8',
  };

  const showCenterAlways = !isPlaying;

  return (
    <div
      style={{ position: 'relative', width: 540, height: 360, color: '#f4f5f8' }}
      onMouseLeave={() => setHovered(false)}
    >
      <div className="stage">
        {/* Live-deforming Liquid Glass backdrop layer */}
        <div ref={glassRef} className="orb-glass" style={orbGlassStyle} />

        {/* Specular SVG shell + inner refractive ring */}
        <svg className="orb-svg" viewBox={`0 0 ${STAGE} ${STAGE}`} width={STAGE} height={STAGE}>
          <defs>
            <linearGradient id="ytOrbRim" x1="0%" y1="0%" x2="100%" y2="100%">
              <stop offset="0%" stopColor="rgba(255,255,255,0.68)" />
              <stop offset="48%" stopColor="rgba(255,255,255,0.18)" />
              <stop offset="100%" stopColor="rgba(255,255,255,0.34)" />
            </linearGradient>
            <radialGradient id="ytOrbFill" cx="32%" cy="28%" r="72%">
              <stop offset="0%" stopColor="rgba(255,255,255,0.22)" />
              <stop offset="55%" stopColor="rgba(24,26,34,0.24)" />
              <stop offset="100%" stopColor="rgba(8,9,12,0.32)" />
            </radialGradient>
            <linearGradient id="ytOrbInner" x1="15%" y1="0%" x2="85%" y2="100%">
              <stop offset="0%" stopColor="rgba(255,255,255,0.42)" />
              <stop offset="100%" stopColor="rgba(255,255,255,0.08)" />
            </linearGradient>
          </defs>

          <path
            ref={outerPathRef}
            d={REST_OUTER_PATH}
            fill="url(#ytOrbFill)"
            stroke="url(#ytOrbRim)"
            strokeWidth="1.35"
          />

          <path
            ref={innerPathRef}
            d={REST_INNER_PATH}
            fill="none"
            stroke="url(#ytOrbInner)"
            strokeWidth="0.9"
            opacity="0.7"
          />

          <g ref={highlightRef}>
            <path
              d="M 59 68 A 56 56 0 0 1 116 42"
              fill="none"
              stroke="rgba(255,255,255,0.72)"
              strokeWidth="2.4"
              strokeLinecap="round"
              opacity="0.65"
            />
            <circle cx="52" cy="79" r="2.2" fill="rgba(255,255,255,0.6)" />
          </g>
        </svg>

        {/* Interactive 150px hit target */}
        <div
          className="orb-hit"
          style={{ color: fgHex }}
          onMouseEnter={() => setHovered(true)}
          onClick={handleOrbClick}
        >
          <div className={`orb-center ${showCenterAlways ? 'orb-center-visible' : 'orb-center-hidden'}`}>
            {isPlaying ? <PauseGlyph /> : isPaused ? <PlayGlyph /> : <WaveGlyph />}
          </div>
          {!isPlaying && !track && !isBusy ? (
            <div className="orb-mini-label">YouTube</div>
          ) : null}
          {isBusy && !isPlaying ? (
            <div className="orb-mini-label">{state.searching ? 'Buscando…' : 'Cargando…'}</div>
          ) : null}
        </div>
      </div>

      {/* Invisible hover bridge so moving from orb to panel keeps hover active */}
      <div
        className={`bridge ${panelOpen ? 'bridge-active' : ''}`}
        onMouseEnter={() => setHovered(true)}
      />

      {/* Hover / Results Liquid Glass Card */}
      <div
        className={`panel ${panelOpen ? 'panel-open' : ''}`}
        style={panelStyle}
        onMouseEnter={() => setHovered(true)}
      >
        <div className="p-header">
          <div className="p-title-wrap">
            <span className={dotCls} />
            <span className="p-title">YouTube Audio</span>
          </div>
          <div className="p-hdr-actions">
            {(isPlaying || isPaused || state.status === 'loading') && (
              <button
                className="ghost-btn"
                title="Detener"
                onClick={() => apiPost('/api/stop', {})}
              >
                ■
              </button>
            )}
            {pinned && (
              <button
                className="ghost-btn"
                title="Cerrar panel"
                onClick={() => setPinned(false)}
              >
                ×
              </button>
            )}
          </div>
        </div>

        <button
          ref={searchBtnRef}
          className="search-bar"
          title="Escribir aquí para buscar en YouTube o pegar link"
          onClick={openInlineSearch}
        >
          <span className="search-left">
            <SearchGlyph />
            <span>{state.searching ? 'Buscando…' : 'Buscar canción o link…'}</span>
          </span>
          <span className="kbd">⌥Y</span>
        </button>

        {track && (
          <div className="now-playing">
            <div className="np-head">
              <div className="np-meta">
                <div className="np-title" title={track.title}>
                  {track.title}
                </div>
                <div className="np-channel">{track.channel}</div>
              </div>
              <button
                className={`add-btn ${isInPlaylist(track) ? 'add-btn-done' : ''}`}
                title={isInPlaylist(track) ? 'Ya está en tu lista' : 'Agregar a tu lista'}
                onClick={() => apiPost('/api/playlist/add', track)}
              >
                {isInPlaylist(track) ? '✓' : '+'}
              </button>
            </div>

            <div className="prog-wrap">
              <div
                className={`prog-track ${state.is_live ? 'prog-track-live' : ''}`}
                onClick={handleSeekClick}
              >
                <div className="prog-bg">
                  <div
                    ref={progFillRef}
                    className="prog-fill"
                    style={{ width: state.is_live ? '100%' : `${pct.toFixed(2)}%` }}
                  />
                </div>
              </div>
              <div className="prog-times">
                <span ref={posTextRef}>{formatTime(state.position)}</span>
                {state.is_live ? (
                  <span className="live-pill">EN VIVO</span>
                ) : (
                  <span>{formatTime(state.duration)}</span>
                )}
              </div>
            </div>

            <div className="controls">
              <div className="ctrl-group">
                <button
                  className="ctrl-btn"
                  title={playlist.length > 0 ? 'Anterior' : 'Retroceder 10s'}
                  onClick={() =>
                    playlist.length > 0
                      ? apiPost('/api/prev', {})
                      : apiPost('/api/seek', { delta: -10 })
                  }
                >
                  {playlist.length > 0 ? '⏮' : '−10'}
                </button>
                <button
                  className="ctrl-btn ctrl-play"
                  title={isPlaying ? 'Pausar' : 'Reproducir'}
                  onClick={() => apiPost('/api/toggle', {})}
                >
                  {isPlaying ? '❚❚' : '▶'}
                </button>
                <button
                  className="ctrl-btn"
                  title={playlist.length > 0 ? 'Siguiente' : 'Adelantar 10s'}
                  onClick={() =>
                    playlist.length > 0
                      ? apiPost('/api/next', {})
                      : apiPost('/api/seek', { delta: 10 })
                  }
                >
                  {playlist.length > 0 ? '⏭' : '+10'}
                </button>
              </div>

              <div className="vol-wrap" title={`Volumen: ${state.volume}%`}>
                <button
                  className="vol-btn"
                  onClick={() => apiPost('/api/volume', { delta: -10 })}
                >
                  −
                </button>
                <div className="vol-bar" onClick={handleVolClick}>
                  <div className="vol-bg">
                    <div
                      className="vol-fill"
                      style={{ width: `${Math.max(0, Math.min(100, Number(state.volume) || 0))}%` }}
                    />
                  </div>
                </div>
                <button
                  className="vol-btn"
                  onClick={() => apiPost('/api/volume', { delta: 10 })}
                >
                  +
                </button>
              </div>
            </div>
          </div>
        )}

        {showTabs && (
          <div className="results">
            <div className="tab-bar">
              <button
                className={`tab-btn ${activeTab === 'results' ? 'tab-btn-active' : ''}`}
                onClick={() => setTab('results')}
              >
                Resultados
              </button>
              <button
                className={`tab-btn ${activeTab === 'playlist' ? 'tab-btn-active' : ''}`}
                onClick={() => setTab('playlist')}
              >
                Lista ({playlist.length})
              </button>
            </div>

            {activeTab === 'results' && (
              <div>
                {results.length > 0 ? (
                  results.map((item, idx) => {
                    const isActive =
                      track &&
                      ((item.id && track.id === item.id) || (item.url && track.url === item.url));
                    const added = isInPlaylist(item);
                    return (
                      <div
                        key={item.id || idx}
                        className={`res-row ${isActive ? 'res-row-active' : ''}`}
                        title={`${item.title} — ${item.channel}`}
                        onClick={() => handlePlayItem(item)}
                      >
                        <div className="res-meta" style={{ flex: 1 }}>
                          <span className="res-title">{item.title}</span>
                          <span className="res-sub">{item.channel}</span>
                        </div>
                        <div className="pl-row-right">
                          <span className="res-dur">
                            {item.duration > 0 ? formatTime(item.duration) : 'LIVE'}
                          </span>
                          <button
                            className={`add-btn ${added ? 'add-btn-done' : ''}`}
                            title={added ? 'Ya está en tu lista' : 'Agregar a la lista'}
                            onClick={(e) => {
                              e.stopPropagation();
                              apiPost('/api/playlist/add', item);
                            }}
                          >
                            {added ? '✓' : '+'}
                          </button>
                        </div>
                      </div>
                    );
                  })
                ) : (
                  <div className="pl-empty">Busca una canción o pega un link de playlist</div>
                )}
              </div>
            )}

            {activeTab === 'playlist' && (
              <div>
                <div className="pl-toolbar">
                  <div className="pl-modes">
                    <button
                      className={`pl-mode-btn ${loopOn ? 'pl-mode-active' : ''}`}
                      title="Repetir lista"
                      onClick={() => apiPost('/api/playlist/mode', { loop: !loopOn })}
                    >
                      ↻ Loop
                    </button>
                    <button
                      className={`pl-mode-btn ${shuffleOn ? 'pl-mode-active' : ''}`}
                      title="Orden aleatorio"
                      onClick={() => apiPost('/api/playlist/mode', { shuffle: !shuffleOn })}
                    >
                      ⇄ Aleatorio
                    </button>
                  </div>
                  {playlist.length > 0 && (
                    <button
                      className="pl-mode-btn"
                      title="Vaciar lista"
                      onClick={() => apiPost('/api/playlist/clear', {})}
                    >
                      Limpiar
                    </button>
                  )}
                </div>

                {playlist.length > 0 ? (
                  <div className="pl-list">
                    {playlist.map((item, idx) => {
                      const isActive =
                        idx === plIndex ||
                        (track &&
                          ((item.id && track.id === item.id) ||
                            (item.url && track.url === item.url)));
                      return (
                        <div
                          key={`${item.id || idx}-${idx}`}
                          className={`res-row ${isActive ? 'res-row-active' : ''}`}
                          title={`${item.title} — ${item.channel}`}
                          onClick={() => apiPost('/api/playlist/play', { index: idx })}
                        >
                          <div className="pl-row-left">
                            <span className="pl-idx">{isActive ? '▶' : idx + 1}</span>
                            <div className="res-meta" style={{ flex: 1 }}>
                              <span className="res-title">{item.title}</span>
                              <span className="res-sub">{item.channel}</span>
                            </div>
                          </div>
                          <div className="pl-row-right">
                            <span className="res-dur pl-dur-hide">
                              {item.duration > 0 ? formatTime(item.duration) : 'LIVE'}
                            </span>
                            <span className="pl-actions">
                              {idx > 0 && (
                                <button
                                  className="pl-act-btn"
                                  title="Subir"
                                  onClick={(e) => {
                                    e.stopPropagation();
                                    apiPost('/api/playlist/move', { from: idx, to: idx - 1 });
                                  }}
                                >
                                  ↑
                                </button>
                              )}
                              {idx < playlist.length - 1 && (
                                <button
                                  className="pl-act-btn"
                                  title="Bajar"
                                  onClick={(e) => {
                                    e.stopPropagation();
                                    apiPost('/api/playlist/move', { from: idx, to: idx + 1 });
                                  }}
                                >
                                  ↓
                                </button>
                              )}
                              <button
                                className="pl-act-btn"
                                title="Quitar de la lista"
                                onClick={(e) => {
                                  e.stopPropagation();
                                  apiPost('/api/playlist/remove', { index: idx });
                                }}
                              >
                                ×
                              </button>
                            </span>
                          </div>
                        </div>
                      );
                    })}
                  </div>
                ) : (
                  <div className="pl-empty">Usa + en un resultado o pega una URL de playlist</div>
                )}
              </div>
            )}
          </div>
        )}

        {state.error && <div className="err-line">{state.error}</div>}
      </div>
    </div>
  );
};

export const render = (props) => <YouTubeOrbWidget {...props} />;
