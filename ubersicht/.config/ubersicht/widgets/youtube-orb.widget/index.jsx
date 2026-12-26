import { React, css, run } from 'uebersicht';

const { useState, useEffect, useRef, useCallback } = React;

const DAEMON_URL = 'http://127.0.0.1:8767';
const ACTION = '"$HOME/Scripts/widgets/actions.sh"';

const STAGE = 210;
const CX = 105;
const CY = 105;
const BASE_R = 75;
const INNER_R = 66;
const MIN_R = 62;
const MAX_R = 99;
const N_PTS = 12;

export const refreshFrequency = 15000;

export const command = 'cat "$HOME/.cache/wal/colors-ubersicht.json" 2>/dev/null || echo "{}"';

const execAction = (args) => {
  run(
    `PATH="/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:$HOME/.local/bin:$PATH" SEQUOIA_NO_REFRESH=1 ${ACTION} ${args}`
  );
};

const sq = (s) => `'${String(s || '').replace(/'/g, "'\\''")}'`;

const apiPost = (path, body) => {
  return fetch(`${DAEMON_URL}${path}`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(body || {}),
  }).catch(() => {});
};

const apiGet = (path) => {
  return fetch(`${DAEMON_URL}${path}`).catch(() => {});
};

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

const RADIO_PRESETS = [
  { id: 'curated', label: 'Top', mode: null },
  { id: 'mexico', label: 'MX', mode: 'mexico' },
  { id: 'lofi', label: 'Lo-Fi', mode: 'tag:lofi' },
  { id: 'jazz', label: 'Jazz', mode: 'tag:jazz' },
  { id: 'classical', label: 'Clásica', mode: 'tag:classical' },
  { id: 'rock', label: 'Rock', mode: 'tag:rock' },
  { id: 'synthwave', label: 'Synth', mode: 'tag:synthwave' },
  { id: 'favs', label: 'Favs', mode: 'favs' },
];

export const className = css`
  top: 18px;
  left: 18px;
  width: 520px;
  height: 500px;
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
    backdrop-filter: blur(36px) saturate(160%) brightness(1.04);
    -webkit-backdrop-filter: blur(36px) saturate(160%) brightness(1.04);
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
    filter: drop-shadow(0 14px 30px rgba(0, 0, 0, 0.45));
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
    transform: scale(0.96);
  }

  .orb-center {
    display: flex;
    align-items: center;
    justify-content: center;
    width: 44px;
    height: 44px;
    border-radius: 999px;
    color: #f4f5f8;
    transition: opacity 180ms ease, transform 180ms ease, background 180ms ease;
  }

  .orb-center-hidden {
    opacity: 0;
    transform: scale(0.9);
  }

  .orb-hit:hover .orb-center-hidden {
    opacity: 0.94;
    transform: scale(1);
    background: rgba(255, 255, 255, 0.1);
  }

  .orb-center-visible {
    opacity: 0.72;
  }

  .orb-hit:hover .orb-center-visible {
    opacity: 1;
    background: rgba(255, 255, 255, 0.12);
  }

  .orb-mini-label {
    position: absolute;
    bottom: 24px;
    left: 16px;
    right: 16px;
    text-align: center;
    font-size: 9.5px;
    font-weight: 500;
    letter-spacing: 0.04em;
    color: #f4f5f8;
    opacity: 0.52;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    pointer-events: none;
  }

  .bridge {
    position: absolute;
    top: 12px;
    left: 160px;
    width: 38px;
    height: 196px;
    pointer-events: none;
  }

  .bridge-active {
    pointer-events: auto;
  }

  .panel {
    position: absolute;
    top: 12px;
    left: 192px;
    width: 306px;
    border-radius: 16px;
    padding: 13px 14px 12px;
    backdrop-filter: blur(42px) saturate(160%) brightness(1.03);
    -webkit-backdrop-filter: blur(42px) saturate(160%) brightness(1.03);
    border: 1px solid rgba(255, 255, 255, 0.14);
    box-shadow:
      0 24px 60px rgba(0, 0, 0, 0.78),
      inset 0 1px 0 rgba(255, 255, 255, 0.18);
    background-color: rgba(10, 11, 16, 0.88);
    background-image: linear-gradient(
      140deg,
      rgba(255, 255, 255, 0.065) 0%,
      rgba(255, 255, 255, 0.01) 46%,
      rgba(255, 255, 255, 0.03) 100%
    );
    pointer-events: none;
    opacity: 0;
    transform: translateX(-8px) scale(0.985);
    transition: opacity 170ms ease, transform 180ms cubic-bezier(0.2, 0.8, 0.2, 1);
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
    color: #f4f5f8;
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

  .dot-mini {
    width: 5px;
    height: 5px;
    border-radius: 999px;
    flex-shrink: 0;
    background: #34d399;
  }

  .dot-mono {
    width: 5px;
    height: 5px;
    border-radius: 999px;
    flex-shrink: 0;
    background: rgba(244, 245, 248, 0.78);
  }

  .p-hdr-actions {
    display: flex;
    align-items: center;
    gap: 3px;
  }

  .quality-pill {
    border: 1px solid rgba(255, 255, 255, 0.12);
    background: rgba(255, 255, 255, 0.06);
    color: rgba(244, 245, 248, 0.75);
    font-family: "JetBrainsMono Nerd Font", ui-monospace, Menlo, monospace;
    font-size: 9px;
    font-weight: 600;
    letter-spacing: 0.02em;
    padding: 2px 6px;
    border-radius: 999px;
    cursor: pointer;
    line-height: 1.25;
    transition: background 130ms ease, border-color 130ms ease, color 130ms ease;
  }

  .quality-pill:hover {
    background: rgba(255, 255, 255, 0.12);
    border-color: rgba(255, 255, 255, 0.24);
    color: #f4f5f8;
  }

  .quality-pill-turbo {
    background: #f4f5f8;
    border-color: #f4f5f8;
    color: #0b0c10;
  }

  .quality-pill-turbo:hover {
    background: rgba(244, 245, 248, 0.88);
    border-color: rgba(244, 245, 248, 0.88);
    color: #0b0c10;
  }

  .ghost-btn {
    background: transparent;
    border: none;
    border-radius: 6px;
    color: inherit;
    font-family: inherit;
    width: 22px;
    height: 22px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    padding: 0;
    cursor: pointer;
    opacity: 0.58;
    line-height: 1;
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
    padding: 6.5px 9px;
    border-radius: 9px;
    border: 1px solid rgba(255, 255, 255, 0.1);
    background: rgba(255, 255, 255, 0.05);
    color: inherit;
    font-family: inherit;
    font-size: 11.2px;
    cursor: pointer;
    text-align: left;
    transition: background 140ms ease, border-color 140ms ease;
  }

  .search-bar:hover {
    background: rgba(255, 255, 255, 0.09);
    border-color: rgba(255, 255, 255, 0.18);
  }

  .search-left {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
    opacity: 0.68;
  }

  .kbd {
    font-family: "JetBrainsMono Nerd Font", ui-monospace, Menlo, monospace;
    font-size: 9px;
    font-weight: 500;
    padding: 1px 5px;
    border-radius: 4px;
    background: rgba(255, 255, 255, 0.07);
    opacity: 0.6;
    flex-shrink: 0;
  }

  /* Flat hairline Now Playing section (no nested card) */
  .hero {
    margin-top: 10px;
    padding-top: 10px;
    border-top: 1px solid rgba(255, 255, 255, 0.08);
  }

  .hero-top {
    display: flex;
    align-items: center;
    gap: 10px;
  }

  .thumb-wrap {
    flex-shrink: 0;
    overflow: hidden;
    border: 1px solid rgba(255, 255, 255, 0.1);
    background: rgba(255, 255, 255, 0.05);
    display: flex;
    align-items: center;
    justify-content: center;
    color: rgba(244, 245, 248, 0.68);
  }

  .thumb-img {
    width: 100%;
    height: 100%;
    object-fit: cover;
    display: block;
    filter: grayscale(100%) contrast(1.05);
    transition: filter 180ms ease;
  }

  .hero:hover .thumb-img,
  .res-row:hover .thumb-img {
    filter: grayscale(25%) contrast(1.04);
  }

  .thumb-fallback-char {
    font-size: 11px;
    font-weight: 600;
    letter-spacing: 0.02em;
    opacity: 0.72;
  }

  .hero-meta {
    min-width: 0;
    flex: 1;
  }

  .np-title {
    font-size: 12.2px;
    font-weight: 600;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    letter-spacing: -0.015em;
  }

  .np-channel {
    font-size: 10.2px;
    opacity: 0.54;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    margin-top: 1px;
  }

  .np-badges {
    display: flex;
    align-items: center;
    gap: 5px;
    margin-top: 3.5px;
  }

  .src-badge {
    font-family: "JetBrainsMono Nerd Font", ui-monospace, Menlo, monospace;
    font-size: 8.5px;
    font-weight: 600;
    letter-spacing: 0.04em;
    padding: 1px 4.5px;
    border-radius: 4px;
    background: rgba(255, 255, 255, 0.08);
    color: rgba(244, 245, 248, 0.72);
  }

  .hero-actions {
    display: flex;
    flex-direction: column;
    gap: 3px;
    flex-shrink: 0;
  }

  .icon-btn {
    background: transparent;
    border: 1px solid transparent;
    border-radius: 6px;
    color: inherit;
    width: 22px;
    height: 22px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    padding: 0;
    cursor: pointer;
    flex-shrink: 0;
    opacity: 0.62;
    transition: background 120ms ease, opacity 120ms ease, border-color 120ms ease, transform 100ms ease;
  }

  .icon-btn:hover {
    background: rgba(255, 255, 255, 0.1);
    opacity: 1;
  }

  .icon-btn:active {
    transform: scale(0.92);
  }

  .icon-btn-active {
    opacity: 1;
    background: rgba(255, 255, 255, 0.12);
    border-color: rgba(255, 255, 255, 0.14);
  }

  .icon-btn-busy {
    opacity: 0.85;
    animation: seqSpin 1.1s linear infinite;
  }

  @keyframes seqSpin {
    from { transform: rotate(0deg); }
    to { transform: rotate(360deg); }
  }

  .prog-wrap {
    margin-top: 9px;
  }

  .prog-track {
    position: relative;
    width: 100%;
    height: 11px;
    display: flex;
    align-items: center;
    cursor: pointer;
  }

  .prog-track-live {
    cursor: default;
  }

  .prog-bg {
    position: relative;
    width: 100%;
    height: 2.5px;
    border-radius: 999px;
    background: rgba(255, 255, 255, 0.12);
    overflow: visible;
  }

  .prog-fill {
    position: relative;
    height: 100%;
    border-radius: 999px;
    background: rgba(244, 245, 248, 0.85);
    transition: width 120ms linear;
  }

  .prog-track:not(.prog-track-live):hover .prog-fill::after {
    content: '';
    position: absolute;
    right: -4px;
    top: 50%;
    transform: translateY(-50%);
    width: 8px;
    height: 8px;
    border-radius: 999px;
    background: #f4f5f8;
    box-shadow: 0 1px 4px rgba(0, 0, 0, 0.55);
  }

  .prog-times {
    display: flex;
    align-items: center;
    justify-content: space-between;
    font-size: 9.5px;
    opacity: 0.5;
    font-variant-numeric: tabular-nums;
    margin-top: 1px;
  }

  .live-pill {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    font-family: "JetBrainsMono Nerd Font", ui-monospace, Menlo, monospace;
    font-size: 8.5px;
    font-weight: 600;
    letter-spacing: 0.05em;
    color: rgba(244, 245, 248, 0.78);
  }

  /* Monochrome Transport Row */
  .transport {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    margin-top: 7px;
  }

  .tr-main {
    display: flex;
    align-items: center;
    gap: 3px;
  }

  .tr-btn {
    background: transparent;
    border: none;
    border-radius: 7px;
    color: inherit;
    font-family: "JetBrainsMono Nerd Font", ui-monospace, Menlo, monospace;
    font-size: 9.5px;
    font-weight: 600;
    width: 24px;
    height: 24px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    padding: 0;
    cursor: pointer;
    opacity: 0.62;
    line-height: 1;
    transition: background 120ms ease, opacity 120ms ease, transform 100ms ease;
  }

  .tr-btn:hover {
    background: rgba(255, 255, 255, 0.09);
    opacity: 1;
  }

  .tr-btn:active {
    transform: scale(0.92);
  }

  .tr-btn-active {
    background: rgba(255, 255, 255, 0.12);
    color: #f4f5f8;
    opacity: 1;
  }

  .tr-play-circle {
    width: 30px;
    height: 30px;
    margin: 0 2px;
    border-radius: 999px;
    border: none;
    background: #f4f5f8;
    color: #0b0c10;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    padding: 0;
    cursor: pointer;
    transition: transform 110ms ease, opacity 120ms ease;
  }

  .tr-play-circle:hover {
    opacity: 0.88;
  }

  .tr-play-circle:active {
    transform: scale(0.94);
  }

  .vol-wrap {
    display: flex;
    align-items: center;
    gap: 5px;
    justify-content: flex-end;
    min-width: 78px;
  }

  .vol-btn {
    background: transparent;
    border: none;
    border-radius: 5px;
    color: inherit;
    width: 20px;
    height: 20px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    padding: 0;
    cursor: pointer;
    opacity: 0.6;
    line-height: 1;
  }

  .vol-btn:hover {
    background: rgba(255, 255, 255, 0.09);
    opacity: 1;
  }

  .vol-bar {
    width: 50px;
    height: 12px;
    display: flex;
    align-items: center;
    cursor: pointer;
  }

  .vol-bg {
    width: 100%;
    height: 2.5px;
    border-radius: 999px;
    background: rgba(255, 255, 255, 0.14);
    overflow: hidden;
  }

  .vol-fill {
    height: 100%;
    border-radius: 999px;
    background: rgba(244, 245, 248, 0.82);
  }

  /* Tabs Section */
  .tabs-section {
    margin-top: 10px;
    padding-top: 9px;
    border-top: 1px solid rgba(255, 255, 255, 0.08);
  }

  .tab-bar {
    display: grid;
    grid-template-columns: repeat(4, 1fr);
    gap: 2px;
    padding: 2.5px;
    border-radius: 9px;
    background: rgba(255, 255, 255, 0.05);
    margin-bottom: 7px;
  }

  .tab-btn {
    border: none;
    background: transparent;
    color: inherit;
    font-family: inherit;
    font-size: 10px;
    font-weight: 500;
    padding: 4px 3px;
    border-radius: 6.5px;
    cursor: pointer;
    opacity: 0.56;
    white-space: nowrap;
    transition: background 120ms ease, opacity 120ms ease;
  }

  .tab-btn:hover {
    opacity: 0.88;
  }

  .tab-btn-active {
    background: rgba(255, 255, 255, 0.14);
    font-weight: 600;
    opacity: 1;
  }

  .list-scroll {
    max-height: 184px;
    overflow-y: auto;
    margin: 0 -6px;
    padding: 0 6px;
  }

  .list-scroll::-webkit-scrollbar {
    width: 3px;
  }

  .list-scroll::-webkit-scrollbar-thumb {
    background: rgba(255, 255, 255, 0.16);
    border-radius: 999px;
  }

  .res-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 5.5px 6px;
    margin: 0 -6px;
    border-radius: 8px;
    border-bottom: 1px solid rgba(255, 255, 255, 0.05);
    cursor: pointer;
    transition: background 120ms ease;
  }

  .res-row:last-child {
    border-bottom: none;
  }

  .res-row:hover {
    background: rgba(255, 255, 255, 0.06);
  }

  .res-row-active {
    background: rgba(255, 255, 255, 0.07);
  }

  .res-meta {
    min-width: 0;
    flex: 1;
    display: flex;
    flex-direction: column;
  }

  .res-title-row {
    display: flex;
    align-items: center;
    gap: 5px;
    min-width: 0;
  }

  .res-title {
    font-size: 11px;
    font-weight: 500;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .res-title-active {
    font-weight: 600;
  }

  .res-sub {
    font-size: 9.6px;
    opacity: 0.48;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    margin-top: 1px;
  }

  .res-right {
    display: flex;
    align-items: center;
    gap: 3px;
    flex-shrink: 0;
  }

  .res-dur {
    font-size: 9.3px;
    opacity: 0.46;
    font-variant-numeric: tabular-nums;
    margin-right: 1px;
  }

  .mini-btn {
    background: transparent;
    border: none;
    border-radius: 5px;
    color: inherit;
    width: 20px;
    height: 20px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    padding: 0;
    cursor: pointer;
    opacity: 0.56;
    line-height: 1;
    transition: background 120ms ease, opacity 120ms ease;
  }

  .mini-btn:hover {
    background: rgba(255, 255, 255, 0.12);
    opacity: 1;
  }

  .mini-btn-active {
    opacity: 1;
    color: #f4f5f8;
  }

  .mini-btn-busy {
    opacity: 0.85;
    animation: seqSpin 1.1s linear infinite;
  }

  .toolbar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    margin-bottom: 6px;
  }

  .toolbar-group {
    display: flex;
    align-items: center;
    gap: 4px;
  }

  .chip {
    background: rgba(255, 255, 255, 0.06);
    border: none;
    border-radius: 999px;
    color: rgba(244, 245, 248, 0.72);
    font-family: inherit;
    font-size: 9.5px;
    font-weight: 500;
    padding: 2.5px 7.5px;
    cursor: pointer;
    white-space: nowrap;
    line-height: 1.3;
    transition: background 120ms ease, color 120ms ease;
  }

  .chip:hover {
    background: rgba(255, 255, 255, 0.12);
    color: #f4f5f8;
  }

  .chip-active {
    background: #f4f5f8;
    color: #0b0c10;
    font-weight: 600;
  }

  .chip-active:hover {
    background: rgba(244, 245, 248, 0.88);
    color: #0b0c10;
  }

  .preset-row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px;
    margin-bottom: 6px;
  }

  .bitrate-pill {
    font-family: "JetBrainsMono Nerd Font", ui-monospace, Menlo, monospace;
    font-size: 8.5px;
    font-weight: 500;
    padding: 1px 4px;
    border-radius: 4px;
    background: rgba(255, 255, 255, 0.06);
    color: rgba(244, 245, 248, 0.6);
    white-space: nowrap;
  }

  .pl-idx {
    font-size: 9.3px;
    opacity: 0.42;
    width: 12px;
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
    width: 18px;
    height: 18px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    padding: 0;
    cursor: pointer;
    opacity: 0.62;
    line-height: 1;
  }

  .pl-act-btn:hover {
    background: rgba(255, 255, 255, 0.14);
    opacity: 1;
  }

  .pl-empty {
    font-size: 10.4px;
    opacity: 0.5;
    text-align: center;
    padding: 14px 8px;
  }

  .err-line {
    margin-top: 8px;
    font-size: 10px;
    color: rgba(244, 245, 248, 0.78);
    background: rgba(255, 255, 255, 0.06);
    border: 1px solid rgba(255, 255, 255, 0.1);
    padding: 5px 8px;
    border-radius: 7px;
    word-break: break-word;
  }
`;

/* ── Uniform thin-stroke monochrome SVG icons (strokeWidth 1.5) ── */
const WaveGlyph = () => (
  <svg width="20" height="20" viewBox="0 0 20 20" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round">
    <path d="M4 10v0.01" />
    <path d="M7.5 6.5v7" />
    <path d="M11 4.5v11" />
    <path d="M14.5 7.5v5" />
    <path d="M17.5 10v0.01" />
  </svg>
);

const PlayGlyph = ({ size = 14 }) => (
  <svg width={size} height={size} viewBox="0 0 16 16" fill="currentColor">
    <path d="M4.6 3.1a.6.6 0 0 1 .92-.5l7.2 4.9a.6.6 0 0 1 0 1l-7.2 4.9a.6.6 0 0 1-.92-.5V3.1Z" />
  </svg>
);

const PauseGlyph = ({ size = 14 }) => (
  <svg width={size} height={size} viewBox="0 0 16 16" fill="currentColor">
    <rect x="3.9" y="3" width="2.7" height="10" rx="0.9" />
    <rect x="9.4" y="3" width="2.7" height="10" rx="0.9" />
  </svg>
);

const StopGlyph = ({ size = 10 }) => (
  <svg width={size} height={size} viewBox="0 0 12 12" fill="none" stroke="currentColor" strokeWidth="1.4">
    <rect x="2" y="2" width="8" height="8" rx="1.4" />
  </svg>
);

const CloseGlyph = ({ size = 12 }) => (
  <svg width={size} height={size} viewBox="0 0 14 14" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round">
    <path d="M3.5 3.5l7 7M10.5 3.5l-7 7" />
  </svg>
);

const SearchGlyph = () => (
  <svg width="12.5" height="12.5" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round">
    <circle cx="7" cy="7" r="4.5" />
    <path d="M10.5 10.5L13.8 13.8" />
  </svg>
);

const PrevGlyph = () => (
  <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round">
    <path d="M4 3.5v9" />
    <path d="M12.2 3.8L6.5 8l5.7 4.2V3.8Z" />
  </svg>
);

const NextGlyph = () => (
  <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round">
    <path d="M12 3.5v9" />
    <path d="M3.8 3.8L9.5 8l-5.7 4.2V3.8Z" />
  </svg>
);

const ShuffleGlyph = () => (
  <svg width="12.5" height="12.5" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.45" strokeLinecap="round" strokeLinejoin="round">
    <path d="M2.5 4.5h2.2c1 0 1.7.5 2.4 1.5l2.2 4c.7 1 1.4 1.5 2.4 1.5h1.8" />
    <path d="M12 9.8l1.7 1.7-1.7 1.7" />
    <path d="M2.5 11.5h2.2c.9 0 1.5-.4 2.1-1.1" />
    <path d="M9.6 5.6c.6-.7 1.2-1.1 2.1-1.1h1.8" />
    <path d="M12 2.8l1.7 1.7-1.7 1.7" />
  </svg>
);

const LoopGlyph = () => (
  <svg width="12.5" height="12.5" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.45" strokeLinecap="round" strokeLinejoin="round">
    <path d="M12 4.5H5.2A2.7 2.7 0 0 0 2.5 7.2v.3" />
    <path d="M10.4 2.9l1.8 1.6-1.8 1.6" />
    <path d="M4 11.5h6.8a2.7 2.7 0 0 0 2.7-2.7v-.3" />
    <path d="M5.6 13.1l-1.8-1.6 1.8-1.6" />
  </svg>
);

const DownloadGlyph = ({ size = 12.5 }) => (
  <svg width={size} height={size} viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round">
    <path d="M8 2.8v7.4" />
    <path d="M5.2 7.5L8 10.3l2.8-2.8" />
    <path d="M3.2 12.8h9.6" />
  </svg>
);

const CheckGlyph = ({ size = 12 }) => (
  <svg width={size} height={size} viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round">
    <path d="M3.5 8.4l3 3 6-6.6" />
  </svg>
);

const SpinnerGlyph = ({ size = 12 }) => (
  <svg width={size} height={size} viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round">
    <path d="M8 2.5a5.5 5.5 0 1 1-4.8 2.8" />
  </svg>
);

const PlusGlyph = ({ size = 12 }) => (
  <svg width={size} height={size} viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.55" strokeLinecap="round">
    <path d="M8 3.2v9.6M3.2 8h9.6" />
  </svg>
);

const StarGlyph = ({ size = 12.5, filled = false }) => (
  <svg
    width={size}
    height={size}
    viewBox="0 0 16 16"
    fill={filled ? 'currentColor' : 'none'}
    stroke="currentColor"
    strokeWidth="1.4"
    strokeLinecap="round"
    strokeLinejoin="round"
  >
    <path d="M8 2.3l1.75 3.55 3.92.57-2.83 2.76.67 3.9L8 11.24 4.49 13.08l.67-3.9L2.33 6.42l3.92-.57L8 2.3Z" />
  </svg>
);

const VolumeGlyph = ({ level = 80 }) => (
  <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.45" strokeLinecap="round" strokeLinejoin="round">
    <path d="M2.6 6.2h2.2L8 3.4v9.2L4.8 9.8H2.6V6.2Z" />
    {level <= 0 ? (
      <path d="M10.5 6.2l3 3.6M13.5 6.2l-3 3.6" />
    ) : level < 50 ? (
      <path d="M10.6 5.9a3 3 0 0 1 0 4.2" />
    ) : (
      <>
        <path d="M10.4 5.9a3 3 0 0 1 0 4.2" />
        <path d="M12.3 4.2a5.5 5.5 0 0 1 0 7.6" />
      </>
    )}
  </svg>
);

const RadioGlyph = ({ size = 16 }) => (
  <svg width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round">
    <circle cx="12" cy="12" r="2" fill="currentColor" />
    <path d="M8.5 15.5a5 5 0 0 1 0-7" />
    <path d="M15.5 8.5a5 5 0 0 1 0 7" />
    <path d="M5.6 18.4a9 9 0 0 1 0-12.8" />
    <path d="M18.4 5.6a9 9 0 0 1 0 12.8" />
  </svg>
);

const MusicGlyph = ({ size = 16 }) => (
  <svg width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round">
    <path d="M9 18V6l11-2v12" />
    <circle cx="6.5" cy="18" r="2.5" />
    <circle cx="17.5" cy="16" r="2.5" />
  </svg>
);

const ChevronUpGlyph = () => (
  <svg width="10" height="10" viewBox="0 0 12 12" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round">
    <path d="M2.5 7.5L6 4l3.5 3.5" />
  </svg>
);

const ChevronDownGlyph = () => (
  <svg width="10" height="10" viewBox="0 0 12 12" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round">
    <path d="M2.5 4.5L6 8l3.5-3.5" />
  </svg>
);

const ThumbBox = ({ src, fallback, size = 30, radius = 7, isRadio = false }) => {
  const [broken, setBroken] = useState(false);
  useEffect(() => setBroken(false), [src]);
  if (src && !broken) {
    return (
      <div
        className="thumb-wrap"
        style={{ width: size, height: size, borderRadius: radius }}
      >
        <img
          className="thumb-img"
          src={src}
          alt=""
          onError={() => setBroken(true)}
        />
      </div>
    );
  }
  return (
    <div
      className="thumb-wrap"
      style={{ width: size, height: size, borderRadius: radius }}
    >
      {fallback ? (
        <span className="thumb-fallback-char">{fallback}</span>
      ) : isRadio ? (
        <RadioGlyph size={Math.round(size * 0.5)} />
      ) : (
        <MusicGlyph size={Math.round(size * 0.48)} />
      )}
    </div>
  );
};

const YouTubeOrbWidget = ({ output }) => {
  let theme = {};
  try {
    theme = JSON.parse(output || '{}') || {};
  } catch (e) {
    theme = {};
  }

  const bgHex = theme.background || '#edeef2';
  const fgHex = theme.foreground || '#282930';

  const [state, setState] = useState({
    status: 'idle',
    searching: false,
    track: null,
    position: 0,
    duration: 0,
    is_live: false,
    volume: 80,
    quality: 'hifi',
    results: [],
    playlist: [],
    playlist_index: -1,
    loop: false,
    shuffle: false,
    radio_stations: [],
    radio_favorites: [],
    radio_searching: false,
    downloads: {},
    library: [],
    error: null,
    search_seq: 0,
    radio_seq: 0,
  });
  const [hovered, setHovered] = useState(false);
  const [pinned, setPinned] = useState(false);
  const [tab, setTab] = useState('results');
  const [radioPreset, setRadioPreset] = useState('curated');
  const [prevVol, setPrevVol] = useState(80);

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
  const lastRadioSeqRef = useRef(0);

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
    searchingRef.current = Boolean(next.searching || next.radio_searching);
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
    const rseq = Number(next.radio_seq) || 0;
    if (!initSeqSeenRef.current) {
      initSeqSeenRef.current = true;
      lastSeqRef.current = seq;
      lastRadioSeqRef.current = rseq;
      const initRes = Array.isArray(next.results) ? next.results : [];
      const initPl = Array.isArray(next.playlist) ? next.playlist : [];
      const initLib = Array.isArray(next.library) ? next.library : [];
      if (initRes.length === 0 && initPl.length > 0) setTab('playlist');
      else if (initRes.length === 0 && initLib.length > 0) setTab('music');
    } else {
      if (seq > lastSeqRef.current) {
        lastSeqRef.current = seq;
        setPinned(true);
        setTab('results');
      }
      if (rseq > lastRadioSeqRef.current) {
        lastRadioSeqRef.current = rseq;
        setPinned(true);
        setTab('radio');
      }
    }

    setState(next);

    if (
      next.status === 'playing' ||
      next.status === 'loading' ||
      next.searching ||
      next.radio_searching ||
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
    const isRadioTab = tab === 'radio';
    setPinned(true);
    const launch = () => {
      if (!searchBtnRef.current) return;
      const r = searchBtnRef.current.getBoundingClientRect();
      if (!r || r.width < 10) return;
      const cmd = isRadioTab ? 'yt-radio-search-inline' : 'yt-search-inline';
      execAction(
        `${cmd} ${Math.round(r.left)} ${Math.round(r.top)} ${Math.round(r.width)} ${Math.round(r.height)} ${sq(bgHex)} ${sq(fgHex)}`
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
    apiPost('/api/play', {
      id: item.id,
      url: item.url,
      title: item.title,
      channel: item.channel,
      duration: item.duration,
      thumbnail: item.thumbnail,
      source: item.source || 'youtube',
      bitrate: item.bitrate,
      codec: item.codec,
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
    const v = Math.round(pct * 100);
    if (v > 0) setPrevVol(v);
    apiPost('/api/volume', { volume: v });
  };

  const handleMuteToggle = () => {
    const cur = Number(state.volume) || 0;
    if (cur > 0) {
      setPrevVol(cur);
      apiPost('/api/volume', { volume: 0 });
    } else {
      apiPost('/api/volume', { volume: prevVol > 0 ? prevVol : 80 });
    }
  };

  const handleRadioPreset = (p) => {
    setRadioPreset(p.id);
    if (p.mode === 'favs') return;
    if (!p.mode) {
      apiPost('/api/radio/search', { query: '' });
    } else {
      apiPost('/api/radio/search', { mode: p.mode });
    }
  };

  const downloads = state.downloads || {};
  const library = Array.isArray(state.library) ? state.library : [];
  const results = Array.isArray(state.results) ? state.results.slice(0, 6) : [];
  const playlist = Array.isArray(state.playlist) ? state.playlist : [];
  const radioStations = Array.isArray(state.radio_stations) ? state.radio_stations : [];
  const radioFavorites = Array.isArray(state.radio_favorites) ? state.radio_favorites : [];
  const plIndex = typeof state.playlist_index === 'number' ? state.playlist_index : -1;
  const loopOn = Boolean(state.loop);
  const shuffleOn = Boolean(state.shuffle);
  const quality = state.quality === 'fast' ? 'fast' : 'hifi';

  const getDownloadState = (item) => {
    if (!item) return null;
    const dl = downloads[item.id];
    if (dl && dl.status === 'downloading') return 'downloading';
    if (dl && dl.status === 'done') return 'done';
    if (item.source === 'local') return 'done';
    if (item.id && library.some((l) => l.id === item.id)) return 'done';
    return dl && dl.status === 'error' ? 'error' : null;
  };

  const handleDownloadClick = (e, item) => {
    e.stopPropagation();
    if (!item || item.source === 'radio') return;
    const st = getDownloadState(item);
    if (st === 'done') {
      execAction('open-folder "$HOME/Music"');
      return;
    }
    if (st === 'downloading') return;
    apiPost('/api/download', {
      id: item.id,
      url: item.url,
      title: item.title,
      channel: item.channel,
    });
  };

  const isInPlaylist = (item) => {
    if (!item) return false;
    return playlist.some(
      (p) => (item.id && p.id === item.id) || (item.url && p.url === item.url)
    );
  };

  const isRadioFav = (station) => {
    if (!station) return false;
    return radioFavorites.some((f) => f.id === station.id || f.url === station.url);
  };

  const panelOpen = hovered || pinned;
  const isPlaying = state.status === 'playing';
  const isPaused = state.status === 'paused';
  const isBusy =
    state.status === 'loading' || Boolean(state.searching) || Boolean(state.radio_searching);

  const track = state.track;
  const trackIsRadio = track && track.source === 'radio';
  const trackIsLocal = track && track.source === 'local';

  // Single minimal semantic dot matching Flashcards & Kandly
  let dotCls = 'dot';
  if (isBusy) dotCls = 'dot dot-warn';
  else if (isPlaying) dotCls = 'dot dot-live';

  const pct =
    !state.is_live && state.duration > 0
      ? Math.max(0, Math.min(100, (Number(state.position || 0) / state.duration) * 100))
      : 0;

  const orbGlassStyle = {
    backgroundColor: 'rgba(14, 15, 20, 0.30)',
  };

  const trackDlState = track ? getDownloadState(track) : null;
  const trackIsFavRadio =
    trackIsRadio &&
    radioFavorites.some((f) => f.id === track.id || f.url === track.url);

  const visibleRadioList = radioPreset === 'favs' ? radioFavorites : radioStations;

  const heroBadge = () => {
    if (!track) return null;
    if (trackIsRadio) {
      const meta = [track.codec, track.bitrate ? `${track.bitrate}k` : '']
        .filter(Boolean)
        .join(' ');
      return <span className="src-badge">RADIO{meta ? ` · ${meta}` : ''}</span>;
    }
    if (trackIsLocal) {
      return <span className="src-badge">LOCAL · {track.codec || 'M4A'}</span>;
    }
    return <span className="src-badge">{quality === 'hifi' ? 'OPUS 48k' : 'TURBO'}</span>;
  };

  const showCenterAlways = !isPlaying;

  return (
    <div
      style={{ position: 'relative', width: 520, height: 500, color: '#f4f5f8' }}
      onMouseLeave={() => setHovered(false)}
    >
      <div className="stage">
        {/* Pure monochrome Liquid Glass orb */}
        <div ref={glassRef} className="orb-glass" style={orbGlassStyle} />

        <svg className="orb-svg" viewBox={`0 0 ${STAGE} ${STAGE}`} width={STAGE} height={STAGE}>
          <defs>
            <linearGradient id="ytOrbRim" x1="0%" y1="0%" x2="100%" y2="100%">
              <stop offset="0%" stopColor="rgba(255,255,255,0.52)" />
              <stop offset="48%" stopColor="rgba(255,255,255,0.14)" />
              <stop offset="100%" stopColor="rgba(255,255,255,0.26)" />
            </linearGradient>
            <radialGradient id="ytOrbFill" cx="32%" cy="28%" r="72%">
              <stop offset="0%" stopColor="rgba(255,255,255,0.14)" />
              <stop offset="56%" stopColor="rgba(14,15,20,0.28)" />
              <stop offset="100%" stopColor="rgba(6,7,10,0.44)" />
            </radialGradient>
            <linearGradient id="ytOrbInner" x1="15%" y1="0%" x2="85%" y2="100%">
              <stop offset="0%" stopColor="rgba(255,255,255,0.34)" />
              <stop offset="100%" stopColor="rgba(255,255,255,0.06)" />
            </linearGradient>
          </defs>

          <path
            ref={outerPathRef}
            d={REST_OUTER_PATH}
            fill="url(#ytOrbFill)"
            stroke="url(#ytOrbRim)"
            strokeWidth="1.25"
          />

          <path
            ref={innerPathRef}
            d={REST_INNER_PATH}
            fill="none"
            stroke="url(#ytOrbInner)"
            strokeWidth="0.85"
            opacity="0.65"
          />

          <g ref={highlightRef}>
            <path
              d="M 59 68 A 56 56 0 0 1 116 42"
              fill="none"
              stroke="rgba(255,255,255,0.62)"
              strokeWidth="2.1"
              strokeLinecap="round"
              opacity="0.6"
            />
            <circle cx="52" cy="79" r="2" fill="rgba(255,255,255,0.52)" />
          </g>
        </svg>

        <div
          className="orb-hit"
          onMouseEnter={() => setHovered(true)}
          onClick={handleOrbClick}
        >
          <div className={`orb-center ${showCenterAlways ? 'orb-center-visible' : 'orb-center-hidden'}`}>
            {isPlaying ? <PauseGlyph size={17} /> : isPaused ? <PlayGlyph size={17} /> : <WaveGlyph />}
          </div>
          {!isPlaying && !track && !isBusy ? (
            <div className="orb-mini-label">Music</div>
          ) : null}
          {isBusy && !isPlaying ? (
            <div className="orb-mini-label">
              {state.radio_searching ? 'Radio…' : state.searching ? 'Buscando…' : 'Cargando…'}
            </div>
          ) : null}
        </div>
      </div>

      {/* Hover bridge */}
      <div
        className={`bridge ${panelOpen ? 'bridge-active' : ''}`}
        onMouseEnter={() => setHovered(true)}
      />

      {/* Compact Obsidian Monochrome Panel */}
      <div
        className={`panel ${panelOpen ? 'panel-open' : ''}`}
        onMouseEnter={() => setHovered(true)}
      >
        {/* Header */}
        <div className="p-header">
          <div className="p-title-wrap">
            <span className={dotCls} />
            <span className="p-title">Music</span>
          </div>
          <div className="p-hdr-actions">
            <button
              className={`quality-pill ${quality === 'fast' ? 'quality-pill-turbo' : ''}`}
              title={
                quality === 'hifi'
                  ? 'Modo Hi-Fi (Opus 48 kHz) — clic para cambiar a Turbo (~2s)'
                  : 'Modo Turbo (cliente rápido) — clic para cambiar a Hi-Fi (Opus 48 kHz)'
              }
              onClick={() =>
                apiPost('/api/settings', { quality: quality === 'hifi' ? 'fast' : 'hifi' })
              }
            >
              {quality === 'hifi' ? 'Hi-Fi 48k' : 'Turbo'}
            </button>
            {(isPlaying || isPaused || state.status === 'loading') && (
              <button
                className="ghost-btn"
                title="Detener"
                onClick={() => apiPost('/api/stop', {})}
              >
                <StopGlyph size={10} />
              </button>
            )}
            {pinned && (
              <button
                className="ghost-btn"
                title="Cerrar panel"
                onClick={() => setPinned(false)}
              >
                <CloseGlyph size={12} />
              </button>
            )}
          </div>
        </div>

        {/* Context-aware Search Bar */}
        <button
          ref={searchBtnRef}
          className="search-bar"
          title={
            tab === 'radio'
              ? 'Buscar estación de radio o género'
              : 'Buscar canción, link o playlist de YouTube (prefijo radio: para radio)'
          }
          onClick={openInlineSearch}
        >
          <span className="search-left">
            <SearchGlyph />
            <span>
              {tab === 'radio'
                ? state.radio_searching
                  ? 'Buscando estaciones…'
                  : 'Buscar radio o género…'
                : state.searching
                ? 'Buscando…'
                : 'Buscar canción o link…'}
            </span>
          </span>
          <span className="kbd">{tab === 'radio' ? 'Radio' : '⌥Y'}</span>
        </button>

        {/* Flat Hairline Now Playing */}
        {track && (
          <div className="hero">
            <div className="hero-top">
              <ThumbBox
                src={track.thumbnail}
                size={46}
                radius={8}
                isRadio={trackIsRadio}
              />
              <div className="hero-meta">
                <div className="np-title" title={track.title}>
                  {track.title}
                </div>
                <div className="np-channel" title={track.channel}>
                  {track.channel}
                </div>
                <div className="np-badges">{heroBadge()}</div>
              </div>
              <div className="hero-actions">
                {trackIsRadio ? (
                  <button
                    className={`icon-btn ${trackIsFavRadio ? 'icon-btn-active' : ''}`}
                    title={trackIsFavRadio ? 'Quitar de favoritos' : 'Guardar estación favorita'}
                    onClick={() =>
                      apiPost('/api/radio/favorite', {
                        id: track.id,
                        name: track.title,
                        url: track.url,
                        country: '',
                        tags: track.channel,
                        bitrate: track.bitrate || 0,
                        codec: track.codec || '',
                        favicon: track.thumbnail || null,
                      })
                    }
                  >
                    <StarGlyph size={12.5} filled={trackIsFavRadio} />
                  </button>
                ) : (
                  <>
                    <button
                      className={`icon-btn ${
                        trackDlState === 'done'
                          ? 'icon-btn-active'
                          : trackDlState === 'downloading'
                          ? 'icon-btn-busy'
                          : ''
                      }`}
                      title={
                        trackDlState === 'done'
                          ? 'Descargada en ~/Music — clic para abrir carpeta'
                          : trackDlState === 'downloading'
                          ? 'Descargando en ~/Music…'
                          : 'Descargar a ~/Music (M4A alta calidad)'
                      }
                      onClick={(e) => handleDownloadClick(e, track)}
                    >
                      {trackDlState === 'done' ? (
                        <CheckGlyph size={11.5} />
                      ) : trackDlState === 'downloading' ? (
                        <SpinnerGlyph size={11.5} />
                      ) : (
                        <DownloadGlyph size={12} />
                      )}
                    </button>
                    <button
                      className={`icon-btn ${isInPlaylist(track) ? 'icon-btn-active' : ''}`}
                      title={isInPlaylist(track) ? 'Ya está en tu cola' : 'Agregar a la cola'}
                      onClick={() => apiPost('/api/playlist/add', track)}
                    >
                      {isInPlaylist(track) ? <CheckGlyph size={11.5} /> : <PlusGlyph size={11.5} />}
                    </button>
                  </>
                )}
              </div>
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
                  <span className="live-pill">
                    <span className="dot-mono" />
                    EN VIVO
                  </span>
                ) : (
                  <span>{formatTime(state.duration)}</span>
                )}
              </div>
            </div>

            <div className="transport">
              <div className="tr-main">
                <button
                  className={`tr-btn ${shuffleOn ? 'tr-btn-active' : ''}`}
                  title="Aleatorio"
                  onClick={() => apiPost('/api/playlist/mode', { shuffle: !shuffleOn })}
                >
                  <ShuffleGlyph />
                </button>
                <button
                  className="tr-btn"
                  title={playlist.length > 0 ? 'Anterior' : 'Retroceder 10s'}
                  onClick={() =>
                    playlist.length > 0
                      ? apiPost('/api/prev', {})
                      : apiPost('/api/seek', { delta: -10 })
                  }
                >
                  {playlist.length > 0 ? <PrevGlyph /> : '−10'}
                </button>
                <button
                  className="tr-play-circle"
                  title={isPlaying ? 'Pausar' : 'Reproducir'}
                  onClick={() => apiPost('/api/toggle', {})}
                >
                  {isPlaying ? <PauseGlyph size={12.5} /> : <PlayGlyph size={12.5} />}
                </button>
                <button
                  className="tr-btn"
                  title={playlist.length > 0 ? 'Siguiente' : 'Adelantar 10s'}
                  onClick={() =>
                    playlist.length > 0
                      ? apiPost('/api/next', {})
                      : apiPost('/api/seek', { delta: 10 })
                  }
                >
                  {playlist.length > 0 ? <NextGlyph /> : '+10'}
                </button>
                <button
                  className={`tr-btn ${loopOn ? 'tr-btn-active' : ''}`}
                  title="Repetir cola"
                  onClick={() => apiPost('/api/playlist/mode', { loop: !loopOn })}
                >
                  <LoopGlyph />
                </button>
              </div>

              <div className="vol-wrap" title={`Volumen: ${state.volume}%`}>
                <button className="vol-btn" onClick={handleMuteToggle}>
                  <VolumeGlyph level={Number(state.volume) || 0} />
                </button>
                <div className="vol-bar" onClick={handleVolClick}>
                  <div className="vol-bg">
                    <div
                      className="vol-fill"
                      style={{ width: `${Math.max(0, Math.min(100, Number(state.volume) || 0))}%` }}
                    />
                  </div>
                </div>
              </div>
            </div>
          </div>
        )}

        {/* 4 Tabs */}
        <div className="tabs-section">
          <div className="tab-bar">
            <button
              className={`tab-btn ${tab === 'results' ? 'tab-btn-active' : ''}`}
              onClick={() => setTab('results')}
            >
              Buscar
            </button>
            <button
              className={`tab-btn ${tab === 'playlist' ? 'tab-btn-active' : ''}`}
              onClick={() => setTab('playlist')}
            >
              Cola ({playlist.length})
            </button>
            <button
              className={`tab-btn ${tab === 'radio' ? 'tab-btn-active' : ''}`}
              onClick={() => setTab('radio')}
            >
              Radio
            </button>
            <button
              className={`tab-btn ${tab === 'music' ? 'tab-btn-active' : ''}`}
              onClick={() => {
                setTab('music');
                apiGet('/api/library');
              }}
            >
              Music ({library.length})
            </button>
          </div>

          {/* BUSCAR */}
          {tab === 'results' && (
            <div className="list-scroll">
              {results.length > 0 ? (
                results.map((item, idx) => {
                  const isActive =
                    track &&
                    ((item.id && track.id === item.id) || (item.url && track.url === item.url));
                  const added = isInPlaylist(item);
                  const dlState = getDownloadState(item);
                  return (
                    <div
                      key={item.id || idx}
                      className={`res-row ${isActive ? 'res-row-active' : ''}`}
                      title={`${item.title} — ${item.channel}`}
                      onClick={() => handlePlayItem(item)}
                    >
                      <ThumbBox src={item.thumbnail} size={30} radius={6} />
                      <div className="res-meta">
                        <div className="res-title-row">
                          {isActive && <span className="dot-mini" />}
                          <span className={`res-title ${isActive ? 'res-title-active' : ''}`}>
                            {item.title}
                          </span>
                        </div>
                        <span className="res-sub">{item.channel}</span>
                      </div>
                      <div className="res-right">
                        <span className="res-dur">
                          {item.duration > 0 ? formatTime(item.duration) : 'LIVE'}
                        </span>
                        <button
                          className={`mini-btn ${
                            dlState === 'done'
                              ? 'mini-btn-active'
                              : dlState === 'downloading'
                              ? 'mini-btn-busy'
                              : ''
                          }`}
                          title={
                            dlState === 'done'
                              ? 'En ~/Music'
                              : dlState === 'downloading'
                              ? 'Descargando…'
                              : 'Descargar a ~/Music'
                          }
                          onClick={(e) => handleDownloadClick(e, item)}
                        >
                          {dlState === 'done' ? (
                            <CheckGlyph size={11} />
                          ) : dlState === 'downloading' ? (
                            <SpinnerGlyph size={11} />
                          ) : (
                            <DownloadGlyph size={11.5} />
                          )}
                        </button>
                        <button
                          className={`mini-btn ${added ? 'mini-btn-active' : ''}`}
                          title={added ? 'Ya está en la cola' : 'Agregar a la cola'}
                          onClick={(e) => {
                            e.stopPropagation();
                            apiPost('/api/playlist/add', item);
                          }}
                        >
                          {added ? <CheckGlyph size={11} /> : <PlusGlyph size={11} />}
                        </button>
                      </div>
                    </div>
                  );
                })
              ) : (
                <div className="pl-empty">
                  Busca una canción, pega un link de YouTube o usa ⌥Y
                </div>
              )}
            </div>
          )}

          {/* COLA */}
          {tab === 'playlist' && (
            <div>
              <div className="toolbar">
                <div className="toolbar-group">
                  <button
                    className={`chip ${loopOn ? 'chip-active' : ''}`}
                    onClick={() => apiPost('/api/playlist/mode', { loop: !loopOn })}
                  >
                    Loop
                  </button>
                  <button
                    className={`chip ${shuffleOn ? 'chip-active' : ''}`}
                    onClick={() => apiPost('/api/playlist/mode', { shuffle: !shuffleOn })}
                  >
                    Aleatorio
                  </button>
                </div>
                {playlist.length > 0 && (
                  <button
                    className="chip"
                    onClick={() => apiPost('/api/playlist/clear', {})}
                  >
                    Limpiar
                  </button>
                )}
              </div>

              {playlist.length > 0 ? (
                <div className="list-scroll">
                  {playlist.map((item, idx) => {
                    const isActive =
                      idx === plIndex ||
                      (track &&
                        ((item.id && track.id === item.id) ||
                          (item.url && track.url === item.url)));
                    const dlState = getDownloadState(item);
                    return (
                      <div
                        key={`${item.id || idx}-${idx}`}
                        className={`res-row ${isActive ? 'res-row-active' : ''}`}
                        onClick={() => apiPost('/api/playlist/play', { index: idx })}
                      >
                        <div className="pl-row-left">
                          <span className="pl-idx">
                            {isActive ? <span className="dot-mini" style={{ display: 'inline-block' }} /> : idx + 1}
                          </span>
                          <ThumbBox src={item.thumbnail} size={28} radius={6} />
                          <div className="res-meta">
                            <span className={`res-title ${isActive ? 'res-title-active' : ''}`}>
                              {item.title}
                            </span>
                            <span className="res-sub">{item.channel}</span>
                          </div>
                        </div>
                        <div className="res-right">
                          <span className="res-dur pl-dur-hide">
                            {item.duration > 0 ? formatTime(item.duration) : 'LIVE'}
                          </span>
                          <span className="pl-actions">
                            {item.source !== 'radio' && (
                              <button
                                className="pl-act-btn"
                                title={dlState === 'done' ? 'En ~/Music' : 'Descargar a ~/Music'}
                                onClick={(e) => handleDownloadClick(e, item)}
                              >
                                {dlState === 'done' ? (
                                  <CheckGlyph size={10} />
                                ) : dlState === 'downloading' ? (
                                  <SpinnerGlyph size={10} />
                                ) : (
                                  <DownloadGlyph size={10.5} />
                                )}
                              </button>
                            )}
                            {idx > 0 && (
                              <button
                                className="pl-act-btn"
                                title="Subir"
                                onClick={(e) => {
                                  e.stopPropagation();
                                  apiPost('/api/playlist/move', { from: idx, to: idx - 1 });
                                }}
                              >
                                <ChevronUpGlyph />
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
                                <ChevronDownGlyph />
                              </button>
                            )}
                            <button
                              className="pl-act-btn"
                              title="Quitar"
                              onClick={(e) => {
                                e.stopPropagation();
                                apiPost('/api/playlist/remove', { index: idx });
                              }}
                            >
                              <CloseGlyph size={10} />
                            </button>
                          </span>
                        </div>
                      </div>
                    );
                  })}
                </div>
              ) : (
                <div className="pl-empty">Agrega canciones con + o pega una playlist</div>
              )}
            </div>
          )}

          {/* RADIO */}
          {tab === 'radio' && (
            <div>
              <div className="preset-row">
                {RADIO_PRESETS.map((p) => (
                  <button
                    key={p.id}
                    className={`chip ${radioPreset === p.id ? 'chip-active' : ''}`}
                    onClick={() => handleRadioPreset(p)}
                  >
                    {p.label}
                  </button>
                ))}
              </div>
              {visibleRadioList.length > 0 ? (
                <div className="list-scroll">
                  {visibleRadioList.map((st, idx) => {
                    const isActive =
                      track && track.source === 'radio' && (track.url === st.url || track.id === st.id);
                    const fav = isRadioFav(st);
                    const initial = String(st.name || 'R').trim().slice(0, 1).toUpperCase();
                    return (
                      <div
                        key={st.id || idx}
                        className={`res-row ${isActive ? 'res-row-active' : ''}`}
                        title={`${st.name} — ${st.tags || st.country}`}
                        onClick={() => apiPost('/api/radio/play', st)}
                      >
                        <ThumbBox
                          src={st.favicon}
                          fallback={initial}
                          size={30}
                          radius={7}
                          isRadio
                        />
                        <div className="res-meta">
                          <div className="res-title-row">
                            {isActive && <span className="dot-mini" />}
                            <span className={`res-title ${isActive ? 'res-title-active' : ''}`}>
                              {st.name}
                            </span>
                          </div>
                          <span className="res-sub">
                            {[st.country, st.tags].filter(Boolean).join(' · ') || 'Radio en vivo'}
                          </span>
                        </div>
                        <div className="res-right">
                          {(st.codec || st.bitrate > 0) && (
                            <span className="bitrate-pill">
                              {[st.codec, st.bitrate > 0 ? `${st.bitrate}k` : '']
                                .filter(Boolean)
                                .join(' ')}
                            </span>
                          )}
                          <button
                            className={`mini-btn ${fav ? 'mini-btn-active' : ''}`}
                            title={fav ? 'Quitar de favoritos' : 'Guardar en favoritos'}
                            onClick={(e) => {
                              e.stopPropagation();
                              apiPost('/api/radio/favorite', st);
                            }}
                          >
                            <StarGlyph size={11.5} filled={fav} />
                          </button>
                        </div>
                      </div>
                    );
                  })}
                </div>
              ) : (
                <div className="pl-empty">
                  {radioPreset === 'favs'
                    ? 'Aún no tienes estaciones favoritas'
                    : 'Sin estaciones encontradas'}
                </div>
              )}
            </div>
          )}

          {/* MUSIC (LOCAL ~/Music) */}
          {tab === 'music' && (
            <div>
              <div className="toolbar">
                <span style={{ fontSize: 10, opacity: 0.5 }}>
                  ~/Music · {library.length} {library.length === 1 ? 'pista' : 'pistas'}
                </span>
                <div className="toolbar-group">
                  <button
                    className="chip"
                    title="Escanear ~/Music"
                    onClick={() => apiGet('/api/library')}
                  >
                    Actualizar
                  </button>
                  <button
                    className="chip"
                    title="Abrir ~/Music en Finder"
                    onClick={() => execAction('open-folder "$HOME/Music"')}
                  >
                    Carpeta
                  </button>
                </div>
              </div>
              {library.length > 0 ? (
                <div className="list-scroll">
                  {library.map((item, idx) => {
                    const isActive =
                      track && (track.url === item.url || (item.id && track.id === item.id));
                    return (
                      <div
                        key={item.url || idx}
                        className={`res-row ${isActive ? 'res-row-active' : ''}`}
                        title={item.url}
                        onClick={() =>
                          apiPost('/api/play-local', { path: item.url, title: item.title })
                        }
                      >
                        <ThumbBox src={item.thumbnail} size={30} radius={6} />
                        <div className="res-meta">
                          <div className="res-title-row">
                            {isActive && <span className="dot-mini" />}
                            <span className={`res-title ${isActive ? 'res-title-active' : ''}`}>
                              {item.title}
                            </span>
                          </div>
                          <span className="res-sub">{item.channel}</span>
                        </div>
                        <div className="res-right">
                          {item.codec && <span className="bitrate-pill">{item.codec}</span>}
                          <button
                            className="mini-btn"
                            title="Agregar a la cola"
                            onClick={(e) => {
                              e.stopPropagation();
                              apiPost('/api/playlist/add', item);
                            }}
                          >
                            <PlusGlyph size={11} />
                          </button>
                        </div>
                      </div>
                    );
                  })}
                </div>
              ) : (
                <div className="pl-empty">
                  Sin música descargada aún. Pulsa descargar en cualquier canción para guardarla en ~/Music.
                </div>
              )}
            </div>
          )}
        </div>

        {state.error && <div className="err-line">{state.error}</div>}
      </div>
    </div>
  );
};

export const render = ({ output }) => <YouTubeOrbWidget output={output} />;
