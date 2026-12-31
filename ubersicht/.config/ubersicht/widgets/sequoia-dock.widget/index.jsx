import { React, css, run } from 'uebersicht';

const { useState, useEffect, useRef } = React;

export const refreshFrequency = 5000;

export const command =
  'PATH="/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:$HOME/.local/bin:$PATH" "$HOME/Scripts/bin/sequoia-fetch" dock';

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
  bottom: 18px;
  left: 50%;
  transform: translateX(-50%);
  width: auto;
  font-family: -apple-system, BlinkMacSystemFont, "SF Pro Text", "SF Pro Display", system-ui, sans-serif;
  font-size: 12px;
  line-height: 1.4;
  color: #f4f5f8;
  z-index: 10;
  user-select: none;
  -webkit-font-smoothing: antialiased;
  box-sizing: border-box;
  overflow: visible;

  * {
    box-sizing: border-box;
  }

  .dock-bar {
    position: relative;
    display: inline-flex;
    align-items: center;
    gap: 2px;
    padding: 7px 9px;
    border-radius: 20px;
    overflow: visible;
  }

  .dock-bar::before {
    content: '';
    position: absolute;
    top: 0;
    left: 14%;
    right: 14%;
    height: 1px;
    background: linear-gradient(90deg, transparent, rgba(255, 255, 255, 0.22), transparent);
    pointer-events: none;
    z-index: 2;
    transition: opacity 200ms ease;
  }

  .dock-bar::after {
    content: '';
    position: absolute;
    inset: 0;
    border-radius: inherit;
    pointer-events: none;
    z-index: 0;
    background-color: transparent;
    background-image: none;
    border: 1px solid transparent;
    box-shadow: none;
    backdrop-filter: none;
    -webkit-backdrop-filter: none;
    transition:
      background-color 240ms ease,
      border-color 240ms ease,
      box-shadow 260ms ease,
      backdrop-filter 240ms ease,
      -webkit-backdrop-filter 240ms ease;
  }

  .dock-bar > * {
    position: relative;
    z-index: 1;
  }

  .dock-bar:hover::before {
    opacity: 0;
  }

  .dock-bar:hover::after {
    background-color: rgba(14, 15, 20, 0.56);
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

  .dock-item {
    position: relative;
    display: flex;
    align-items: center;
  }

  .dock-item:hover {
    z-index: 40;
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
    background: rgba(255, 255, 255, 0.085);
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
    background: rgba(255, 255, 255, 0.12);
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
    background: rgba(255, 255, 255, 0.09);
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

  .popover-wrap-right {
    left: auto;
    right: -52px;
    transform: translateY(8px) scale(0.985);
  }

  .dock-item:hover .popover-wrap-right {
    transform: translateY(0) scale(1);
  }

  .popover-wrap-shift-left {
    left: 50%;
    transform: translateX(-58%) translateY(8px) scale(0.985);
  }

  .dock-item:hover .popover-wrap-shift-left {
    transform: translateX(-58%) translateY(0) scale(1);
  }

  .popover-card {
    width: 318px;
    border-radius: 16px;
    padding: 15px 17px;
    backdrop-filter: blur(42px) saturate(195%) brightness(1.06);
    -webkit-backdrop-filter: blur(42px) saturate(195%) brightness(1.06);
    border: 1px solid rgba(255, 255, 255, 0.22);
    box-shadow:
      0 26px 60px rgba(0, 0, 0, 0.78),
      inset 0 1px 0 rgba(255, 255, 255, 0.30),
      inset 0 -1px 0 rgba(255, 255, 255, 0.08),
      inset 0 0 24px rgba(255, 255, 255, 0.04);
    background-image: linear-gradient(
      135deg,
      rgba(255, 255, 255, 0.09) 0%,
      rgba(255, 255, 255, 0.015) 48%,
      rgba(255, 255, 255, 0.045) 100%
    );
  }

  .popover-card-narrow {
    width: 306px;
  }

  .popover-card-wide {
    width: 556px;
  }

  .popover-card-wide-sm {
    width: 528px;
  }

  .pop-cols {
    display: grid;
    grid-template-columns: 1fr 1px 1fr;
    gap: 15px;
    align-items: start;
  }

  .pop-cols-sys {
    grid-template-columns: 1fr 1px 1.12fr;
    align-items: center;
  }

  .pop-cols-audio {
    grid-template-columns: 1fr 1px 1.14fr;
    align-items: start;
  }

  .pop-col {
    min-width: 0;
    display: flex;
    flex-direction: column;
  }

  .pop-vsep {
    width: 1px;
    align-self: stretch;
    background: rgba(255, 255, 255, 0.08);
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
    background: rgba(255, 255, 255, 0.22);
  }

  .dot-live {
    background: #34d399;
  }

  .dot-warn {
    background: #fbbf24;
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
    background: rgba(255, 255, 255, 0.16);
  }

  .c-dot-filled {
    background: #f4f5f8;
  }

  .controls {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
  }

  .lock-bar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    margin-top: 10px;
    padding-top: 9px;
    border-top: 1px solid rgba(255, 255, 255, 0.08);
  }

  .lock-left {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
  }

  .lock-icon {
    width: 12px;
    height: 12px;
    flex-shrink: 0;
    opacity: 0.78;
  }

  .lock-meta {
    font-size: 10.5px;
    opacity: 0.58;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .lock-sites {
    margin-top: 4px;
    font-size: 9.6px;
    opacity: 0.45;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .btn-group {
    display: flex;
    align-items: center;
    gap: 3px;
  }

  .pill-primary {
    background: #f4f5f8;
    color: #0b0c10;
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
    background: rgba(255, 255, 255, 0.08);
    opacity: 1;
  }

  .ghost-active {
    background: #f4f5f8;
    color: #0b0c10;
    border-radius: 999px;
    padding: 4px 9px;
    opacity: 1;
  }

  .ghost-active:hover {
    background: #ffffff;
  }

  .ghost-icon {
    padding: 3.5px 6px;
    font-size: 11.5px;
  }

  .hairline {
    height: 1px;
    background: rgba(255, 255, 255, 0.08);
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
    border-bottom: 1px solid rgba(255, 255, 255, 0.06);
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
    background: rgba(255, 255, 255, 0.055);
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
    background: rgba(255, 255, 255, 0.1);
    overflow: hidden;
    margin-bottom: 6px;
  }

  .progress-fill {
    height: 100%;
    border-radius: 999px;
    background: #f4f5f8;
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
    border-bottom: 1px solid rgba(255, 255, 255, 0.06);
    cursor: pointer;
    transition: background 130ms ease;
  }

  .repo-row:last-child {
    border-bottom: none;
    padding-bottom: 2px;
  }

  .repo-row:hover {
    background: rgba(255, 255, 255, 0.06);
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

  .speed-sub {
    font-size: 10px;
    opacity: 0.58;
    padding: 0 0 6px 14px;
    border-bottom: 1px solid rgba(255, 255, 255, 0.06);
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .net-test-btn {
    background: rgba(255, 255, 255, 0.07);
    border: none;
    border-radius: 6px;
    color: inherit;
    font-family: inherit;
    font-size: 10px;
    font-weight: 600;
    padding: 2.5px 7px;
    cursor: pointer;
    opacity: 0.78;
    flex-shrink: 0;
    transition: background 130ms ease, opacity 130ms ease;
  }

  .net-test-btn:hover {
    background: rgba(255, 255, 255, 0.14);
    opacity: 1;
  }

  .metrics {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 12px;
    margin-top: 10px;
    padding-top: 10px;
    border-top: 1px solid rgba(255, 255, 255, 0.08);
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
    background: rgba(255, 255, 255, 0.1);
    overflow: hidden;
  }

  .bar-fill {
    height: 100%;
    border-radius: 999px;
    background: #f4f5f8;
  }

  .tools-line {
    margin-top: 8px;
    font-size: 10.5px;
    opacity: 0.56;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  /* Audio / Bluetooth / Global EQ module */
  .popover-card-audio {
    width: 556px;
  }

  .batt-pill {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    font-size: 10.5px;
    font-weight: 600;
    padding: 2px 7px;
    border-radius: 999px;
    background: rgba(255, 255, 255, 0.075);
    font-variant-numeric: tabular-nums;
    flex-shrink: 0;
  }

  .batt-icon {
    position: relative;
    width: 15px;
    height: 8.5px;
    border: 1.1px solid currentColor;
    border-radius: 2px;
    padding: 1px;
    display: inline-flex;
    align-items: center;
    opacity: 0.78;
  }

  .batt-icon::after {
    content: "";
    position: absolute;
    right: -2.6px;
    top: 2px;
    width: 1.6px;
    height: 3.4px;
    border-radius: 0 1px 1px 0;
    background: currentColor;
  }

  .batt-fill {
    height: 100%;
    border-radius: 1px;
    background: #34d399;
  }

  .batt-fill-low {
    background: #fbbf24;
  }

  .audio-list {
    max-height: 120px;
    overflow-y: auto;
    margin: 0 -4px;
    padding: 0 4px;
  }

  .audio-list::-webkit-scrollbar {
    width: 3px;
  }

  .audio-list::-webkit-scrollbar-thumb {
    background: rgba(255, 255, 255, 0.16);
    border-radius: 999px;
  }

  .audio-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 5px 6px;
    margin: 1px -6px;
    border-radius: 8px;
    cursor: pointer;
    transition: background 120ms ease;
  }

  .audio-row:hover {
    background: rgba(255, 255, 255, 0.065);
  }

  .audio-row-active {
    background: rgba(255, 255, 255, 0.085);
  }

  .audio-row-left {
    display: flex;
    align-items: center;
    gap: 7px;
    min-width: 0;
    flex: 1;
  }

  .audio-row-name {
    font-size: 11.2px;
    font-weight: 500;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .audio-row-name-muted {
    opacity: 0.62;
  }

  .audio-row-right {
    display: flex;
    align-items: center;
    gap: 5px;
    flex-shrink: 0;
  }

  .audio-batt-mini {
    font-size: 10px;
    opacity: 0.6;
    font-variant-numeric: tabular-nums;
  }

  .audio-mini-btn {
    background: rgba(255, 255, 255, 0.08);
    border: none;
    border-radius: 6px;
    color: inherit;
    font-family: inherit;
    font-size: 9.8px;
    font-weight: 600;
    padding: 2.5px 7px;
    cursor: pointer;
    transition: background 120ms ease;
  }

  .audio-mini-btn:hover {
    background: rgba(255, 255, 255, 0.16);
  }

  .audio-mini-btn-dark {
    background: #f4f5f8;
    color: #0b0c10;
  }

  .audio-mini-btn-dark:hover {
    background: #1b1c22;
  }

  .audio-mic-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    margin-top: 7px;
    padding: 6px 0 0;
    border-top: 1px solid rgba(255, 255, 255, 0.08);
  }

  .audio-section {
    margin-top: 9px;
    padding-top: 8px;
    border-top: 1px solid rgba(255, 255, 255, 0.08);
  }

  .audio-section-col {
    margin-top: 0;
    padding-top: 0;
    border-top: none;
  }

  .audio-sec-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    margin-bottom: 6px;
  }

  .audio-sec-title {
    font-size: 11px;
    font-weight: 600;
    opacity: 0.85;
  }

  .eq-preset-grid {
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    gap: 4px;
    margin-bottom: 6px;
  }

  .eq-pill {
    background: rgba(255, 255, 255, 0.065);
    border: 1px solid transparent;
    border-radius: 7px;
    color: inherit;
    font-family: inherit;
    font-size: 9.8px;
    font-weight: 500;
    padding: 4px 4px;
    cursor: pointer;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    transition: background 120ms ease, color 120ms ease;
  }

  .eq-pill:hover {
    background: rgba(255, 255, 255, 0.13);
  }

  .eq-pill-active {
    background: #f4f5f8;
    color: #0b0c10;
    font-weight: 600;
  }

  .eq-pill-active:hover {
    background: #ffffff;
  }

  .eq-svg-wrap {
    border-radius: 10px;
    padding: 4px 6px 2px;
    background: rgba(255, 255, 255, 0.06);
    border: 1px solid rgba(255, 255, 255, 0.12);
    cursor: ns-resize;
  }

  .eq-freq-row {
    display: grid;
    grid-template-columns: repeat(8, 1fr);
    text-align: center;
    font-size: 8.6px;
    opacity: 0.56;
    font-variant-numeric: tabular-nums;
    margin-top: 1px;
  }

  .eq-range-row {
    display: flex;
    justify-content: space-between;
    font-size: 8.4px;
    opacity: 0.42;
    padding: 1px 4px 0;
  }

  .eq-hint {
    font-size: 9.2px;
    opacity: 0.52;
    margin-top: 4px;
    line-height: 1.25;
  }

  .find-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    margin-top: 9px;
    padding-top: 8px;
    border-top: 1px solid rgba(255, 255, 255, 0.08);
  }

  .find-btns {
    display: flex;
    align-items: center;
    gap: 4px;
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
    border-top: 1px solid rgba(255, 255, 255, 0.08);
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
    border-top: 1px solid rgba(255, 255, 255, 0.07);
  }

  .chem-wrap {
    margin-top: 0;
    padding-top: 0;
    border-top: none;
  }

  .chem-svg {
    width: 100%;
    height: auto;
    display: block;
    overflow: visible;
  }

  .chem-footer {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 10px;
    margin-top: 6px;
    padding-top: 6px;
    border-top: 1px solid rgba(255, 255, 255, 0.08);
  }

  .chem-stat {
    display: flex;
    flex-direction: column;
    gap: 1px;
    min-width: 0;
  }

  .chem-stat-right {
    text-align: right;
    align-items: flex-end;
  }

  .chem-stat-k {
    font-size: 8.3px;
    font-weight: 600;
    letter-spacing: 0.05em;
    opacity: 0.56;
  }

  .chem-stat-v {
    font-size: 9.8px;
    font-weight: 600;
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }

  /* ── Dynamic Island (Proactive Pill) ── */
  .dock-stack {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 8px;
  }

  .island-pill {
    position: relative;
    display: inline-flex;
    align-items: center;
    gap: 9px;
    max-width: 440px;
    padding: 6px 10px 6px 12px;
    border-radius: 999px;
    background: rgba(12, 13, 18, 0.84);
    border: 1px solid rgba(255, 255, 255, 0.22);
    backdrop-filter: blur(36px) saturate(190%);
    -webkit-backdrop-filter: blur(36px) saturate(190%);
    box-shadow: 0 12px 30px rgba(0, 0, 0, 0.55), inset 0 1px 0 rgba(255, 255, 255, 0.26);
    color: #f4f5f8;
    overflow: hidden;
    animation: seqIslandIn 220ms cubic-bezier(0.2, 0.85, 0.2, 1);
  }

  @keyframes seqIslandIn {
    from {
      opacity: 0;
      transform: translateY(8px) scale(0.95);
    }
    to {
      opacity: 1;
      transform: translateY(0) scale(1);
    }
  }

  .island-title {
    font-size: 11.5px;
    font-weight: 500;
    max-width: 220px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .island-meta {
    font-size: 10.5px;
    opacity: 0.58;
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }

  .island-progress {
    position: absolute;
    left: 14px;
    right: 14px;
    bottom: 0;
    height: 1.5px;
    background: rgba(255, 255, 255, 0.12);
  }

  .island-progress-fill {
    height: 100%;
    background: rgba(244, 245, 248, 0.78);
    transition: width 400ms linear;
  }

  .island-close {
    background: transparent;
    border: none;
    color: inherit;
    opacity: 0.45;
    font-size: 12px;
    line-height: 1;
    cursor: pointer;
    padding: 0 3px;
  }

  .island-close:hover {
    opacity: 0.95;
  }

  /* ── Workspaces & Privacy Pill ── */
  .ws-strip {
    display: inline-flex;
    align-items: center;
    gap: 2px;
    padding: 0 2px;
  }

  .ws-btn {
    min-width: 20px;
    height: 20px;
    padding: 0 5px;
    border: none;
    border-radius: 7px;
    background: transparent;
    color: inherit;
    font-family: inherit;
    font-size: 10.5px;
    font-weight: 500;
    font-variant-numeric: tabular-nums;
    opacity: 0.46;
    cursor: pointer;
    transition: background 130ms ease, opacity 130ms ease;
  }

  .ws-btn:hover {
    opacity: 0.9;
    background: rgba(255, 255, 255, 0.08);
  }

  .ws-btn-active {
    background: rgba(255, 255, 255, 0.18);
    opacity: 1;
    font-weight: 600;
  }

  .priv-dots {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    margin: 0 4px 0 2px;
  }

  .priv-dot {
    width: 6px;
    height: 6px;
    border-radius: 999px;
  }

  .priv-mic { background: #f97316; }
  .priv-screen { background: #ef4444; }
  .priv-idle { background: #60a5fa; }
  .priv-showcase { background: #a78bfa; }

  /* ── Clock Tool Tabs ── */
  .tab-bar {
    display: inline-flex;
    align-items: center;
    gap: 2px;
    padding: 2px;
    border-radius: 8px;
    background: rgba(255, 255, 255, 0.06);
    margin-bottom: 10px;
  }

  .tab-btn {
    border: none;
    border-radius: 6px;
    background: transparent;
    color: inherit;
    font-family: inherit;
    font-size: 10.5px;
    font-weight: 500;
    padding: 3px 9px;
    opacity: 0.62;
    cursor: pointer;
  }

  .tab-btn-active {
    background: rgba(255, 255, 255, 0.16);
    opacity: 1;
  }

  .lap-list {
    margin-top: 8px;
    display: flex;
    flex-direction: column;
    gap: 2px;
    font-size: 10.5px;
    opacity: 0.64;
    font-variant-numeric: tabular-nums;
  }

  /* ── Weather SVG ── */
  .weather-box {
    margin-top: 10px;
    padding-top: 9px;
    border-top: 1px solid rgba(255, 255, 255, 0.08);
  }

  .weather-hdr {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    margin-bottom: 5px;
  }

  .weather-temp {
    font-size: 16px;
    font-weight: 600;
    font-variant-numeric: tabular-nums;
  }

  /* ── Settings / Appearance Popover ── */
  .theme-grid {
    display: grid;
    grid-template-columns: repeat(5, 1fr);
    gap: 6px;
    margin-bottom: 10px;
  }

  .theme-chip {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 4px;
    padding: 6px 3px;
    border-radius: 9px;
    border: 1px solid rgba(255, 255, 255, 0.12);
    background: rgba(255, 255, 255, 0.04);
    color: inherit;
    font-family: inherit;
    font-size: 9px;
    cursor: pointer;
    transition: border-color 140ms ease, background 140ms ease;
  }

  .theme-chip:hover {
    background: rgba(255, 255, 255, 0.09);
  }

  .theme-chip-active {
    border-color: rgba(255, 255, 255, 0.62);
    background: rgba(255, 255, 255, 0.12);
  }

  .theme-swatch {
    width: 24px;
    height: 14px;
    border-radius: 4px;
    border: 1px solid rgba(255, 255, 255, 0.25);
    display: flex;
    align-items: center;
    justify-content: flex-end;
    padding-right: 3px;
  }

  .theme-swatch-dot {
    width: 5px;
    height: 5px;
    border-radius: 999px;
  }

  .toggle-grid {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 5px;
  }

  .toggle-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 4.5px 7px;
    border-radius: 8px;
    background: rgba(255, 255, 255, 0.04);
    border: 1px solid rgba(255, 255, 255, 0.06);
    color: inherit;
    font-family: inherit;
    font-size: 10.5px;
    cursor: pointer;
    text-align: left;
  }

  .toggle-row:hover {
    background: rgba(255, 255, 255, 0.09);
  }

  .toggle-row-on {
    border-color: rgba(52, 211, 153, 0.42);
    background: rgba(52, 211, 153, 0.10);
  }

  .wall-strip {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
    margin-top: 6px;
  }

  .dock-temp {
    font-size: 11px;
    font-weight: 500;
    opacity: 0.62;
    font-variant-numeric: tabular-nums;
    padding-right: 5px;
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
          <stop offset="0%" stopColor="#f4f5f8" stopOpacity="0.18" />
          <stop offset="100%" stopColor="#f4f5f8" stopOpacity="0" />
        </linearGradient>
      </defs>
      <line
        x1="0"
        y1={(height / 2).toFixed(1)}
        x2={width}
        y2={(height / 2).toFixed(1)}
        stroke="rgba(255, 255, 255, 0.08)"
        strokeWidth="1"
        strokeDasharray="2 2"
      />
      <path d={areaD} fill={`url(#${gradId})`} />
      <path
        d={lineD}
        fill="none"
        stroke="#f4f5f8"
        strokeWidth="1.45"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
      <circle cx={last[0]} cy={last[1]} r="2.4" fill="#f4f5f8" />
    </svg>
  );
};

const CaffeineMonitor = ({ compute = {}, disk = {}, theme = {} }) => {
  const fg = '#f4f5f8';
  const bg = '#14151b';
  const muted = 'rgba(244, 245, 248, 0.62)';

  const cpuPct = Math.max(0, Math.min(100, Number(compute.cpu_pct) || 0));
  const memPct = Math.max(0, Math.min(100, Number(compute.mem_pct) || 0));
  const memUsed = compute.mem_used_gb || 0;
  const memTotal = compute.mem_total_gb || 8;
  const swapUsed = Math.round(Number(compute.swap_used_mb) || 0);
  const swapPct = Math.max(0, Math.min(100, Math.round(Number(compute.swap_pct) || 0)));
  const swapLabel =
    swapUsed >= 1024
      ? `${(swapUsed / 1024).toFixed(1)}G · ${swapPct}%`
      : `${swapUsed}M · ${swapPct}%`;
  const diskFree = disk.free_gb || 0;
  const diskPct = Math.max(0, Math.min(100, Math.round(Number(disk.pct) || 0)));
  const uptime = compute.uptime || '--';
  const cpuTemp = Number.isFinite(Number(compute.cpu_temp_c)) ? Number(compute.cpu_temp_c) : null;
  const gpuTemp = Number.isFinite(Number(compute.gpu_temp_c)) ? Number(compute.gpu_temp_c) : null;
  const tempColor =
    cpuTemp != null && cpuTemp >= 80
      ? '#e87a90'
      : cpuTemp != null && cpuTemp >= 65
      ? '#e5a657'
      : muted;
  const sensorLine =
    cpuTemp != null && gpuTemp != null
      ? `SoC ${Math.round(cpuTemp)}° · GPU ${Math.round(gpuTemp)}°`
      : cpuTemp != null
      ? `SoC ${Math.round(cpuTemp)}°C`
      : '';

  const cpuFillOp = (0.03 + 0.14 * (cpuPct / 100)).toFixed(3);
  const memFillOp = (0.03 + 0.14 * (memPct / 100)).toFixed(3);

  const hexPts = '118,56 156.1,78 156.1,122 118,144 79.9,122 79.9,78';
  const pentPts = '156.1,78 198.0,64.4 223.9,100.0 198.0,135.6 156.1,122';
  const strokeProps = {
    stroke: fg,
    strokeWidth: 1.75,
    strokeLinecap: 'round',
    strokeLinejoin: 'round',
  };
  const labelFont = {
    fontFamily: 'JetBrainsMono Nerd Font, ui-monospace, SF Mono, monospace',
  };

  return (
    <div className="chem-wrap">
      <svg
        className="chem-svg"
        viewBox="0 0 284 186"
        role="img"
        aria-label="Monitor de sistema en estructura de cafeína"
      >
        <defs>
          <mask id="caffeine-n-mask">
            <rect x="0" y="0" width="284" height="186" fill="white" />
            {[
              [79.9, 78],
              [118, 144],
              [198.0, 64.4],
              [198.0, 135.6],
            ].map(([nx, ny]) => (
              <circle key={`mask-${nx}-${ny}`} cx={nx} cy={ny} r="8" fill="black" />
            ))}
          </mask>
        </defs>

        {/* Top metadata */}
        <text x="4" y="13" fill={fg} fontSize="10" fontWeight="600" {...labelFont}>
          macOS
        </text>
        <text x="4" y="25" fill={muted} fontSize="9.5" {...labelFont}>
          up {uptime}
        </text>
        <text
          x="280"
          y="13"
          textAnchor="end"
          fill={muted}
          fontSize="9.5"
          letterSpacing="0.03em"
          {...labelFont}
        >
          C₈H₁₀N₄O₂
        </text>
        {sensorLine && (
          <text
            x="280"
            y="25"
            textAnchor="end"
            fill={tempColor}
            fontSize="8.8"
            {...labelFont}
          >
            {sensorLine}
          </text>
        )}

        {/* Ring fills reflecting CPU (6-ring) and RAM (5-ring) */}
        <polygon points={hexPts} fill={fg} fillOpacity={cpuFillOp} stroke="none" />
        <polygon points={pentPts} fill={fg} fillOpacity={memFillOp} stroke="none" />

        {/* Masked ring skeletons, double bonds, carbonyls, and methyl lines */}
        <g mask="url(#caffeine-n-mask)">
          <polygon points={hexPts} fill="none" {...strokeProps} />
          <polygon points={pentPts} fill="none" {...strokeProps} />

          {/* Double bonds inside rings: C5=C4 and C8=N9 */}
          <line x1="150.5" y1="82" x2="150.5" y2="118" {...strokeProps} strokeWidth="1.4" />
          <line x1="216.2" y1="100.5" x2="196.2" y2="128.0" {...strokeProps} strokeWidth="1.4" />

          {/* C6=O carbonyl (vertical) */}
          <line x1="115.6" y1="56" x2="115.6" y2="34" {...strokeProps} strokeWidth="1.5" />
          <line x1="120.4" y1="56" x2="120.4" y2="34" {...strokeProps} strokeWidth="1.5" />

          {/* C2=O carbonyl (down-left) */}
          <line x1="78.7" y1="119.9" x2="56.8" y2="132.5" {...strokeProps} strokeWidth="1.5" />
          <line x1="81.1" y1="124.1" x2="59.2" y2="136.7" {...strokeProps} strokeWidth="1.5" />

          {/* Methyl substituent bonds: N1-CH3, N3-CH3, N7-CH3 */}
          <line x1="79.9" y1="78" x2="56" y2="64" {...strokeProps} />
          <line x1="118" y1="144" x2="118" y2="169" {...strokeProps} />
          <line x1="198.0" y1="64.4" x2="214.5" y2="42.0" {...strokeProps} />
        </g>

        <text x="118" y="27" textAnchor="middle" fill={fg} fontSize="11.5" fontWeight="700" {...labelFont}>
          O
        </text>
        <text x="49" y="143" textAnchor="middle" fill={fg} fontSize="11.5" fontWeight="700" {...labelFont}>
          O
        </text>

        <text x="41" y="63" textAnchor="middle" fill={fg} fontSize="10" fontWeight="600" {...labelFont}>
          H₃C
        </text>
        <text x="118" y="182" textAnchor="middle" fill={fg} fontSize="10" fontWeight="600" {...labelFont}>
          CH₃
        </text>
        <text x="226" y="36" textAnchor="middle" fill={fg} fontSize="10" fontWeight="600" {...labelFont}>
          CH₃
        </text>

        {/* Heteroatom Nitrogen labels cut cleanly via SVG mask */}
        {[
          [79.9, 78],
          [118, 144],
          [198.0, 64.4],
          [198.0, 135.6],
        ].map(([nx, ny]) => (
          <text
            key={`${nx}-${ny}`}
            x={nx}
            y={ny + 4}
            textAnchor="middle"
            fill={fg}
            fontSize="11.5"
            fontWeight="700"
            {...labelFont}
          >
            N
          </text>
        ))}

        {/* CPU metric inside 6-membered ring */}
        <text
          x="118"
          y={cpuTemp != null ? '88' : '93'}
          textAnchor="middle"
          fill={muted}
          fontSize="8.5"
          fontWeight="600"
          letterSpacing="0.06em"
          {...labelFont}
        >
          CPU
        </text>
        <text
          x="118"
          y={cpuTemp != null ? '104' : '110'}
          textAnchor="middle"
          fill={fg}
          fontSize="14"
          fontWeight="700"
          {...labelFont}
        >
          {cpuPct}%
        </text>
        {cpuTemp != null && (
          <text
            x="118"
            y="117"
            textAnchor="middle"
            fill={tempColor}
            fontSize="7.8"
            {...labelFont}
          >
            {Math.round(cpuTemp)}°C
          </text>
        )}

        {/* RAM metric inside 5-membered ring */}
        <text
          x="184"
          y="88"
          textAnchor="middle"
          fill={muted}
          fontSize="8.2"
          fontWeight="600"
          letterSpacing="0.06em"
          {...labelFont}
        >
          RAM
        </text>
        <text
          x="184"
          y="103"
          textAnchor="middle"
          fill={fg}
          fontSize="13"
          fontWeight="700"
          {...labelFont}
        >
          {memPct}%
        </text>
        <text
          x="184"
          y="114.5"
          textAnchor="middle"
          fill={muted}
          fontSize="7.2"
          {...labelFont}
        >
          {memUsed}/{memTotal}G
        </text>
      </svg>

      <div className="chem-footer mono">
        <div className="chem-stat">
          <span className="chem-stat-k">DISCO</span>
          <span className="chem-stat-v">{diskFree}G libres ({diskPct}%)</span>
        </div>
        <div className="chem-stat chem-stat-right">
          <span className="chem-stat-k">SWAP</span>
          <span className="chem-stat-v">{swapLabel}</span>
        </div>
      </div>
    </div>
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
  if (!count || count <= 0) return 'rgba(255, 255, 255, 0.08)';
  if (count === 1) return 'rgba(255, 255, 255, 0.28)';
  if (count <= 3) return 'rgba(255, 255, 255, 0.50)';
  if (count <= 6) return 'rgba(255, 255, 255, 0.74)';
  return '#ffffff';
}

const EQ_LABELS = ['64', '125', '250', '500', '1k', '2k', '4k', '8k'];
const EQ_PRESET_NAMES = ['Standard', 'Bass Boost', 'Clear Voice', 'Immersive', 'Custom 1', 'Custom 2'];
const EQ_PRESET_VALUES = {
  Standard: [0, 0, 0, 0, 0, 0, 0, 0],
  'Bass Boost': [5.5, 4.5, 2.5, 0, -0.5, 0.5, 1.5, 1],
  'Clear Voice': [-2, -1, 0.5, 3, 4.5, 3.5, 1.5, 0],
  Immersive: [3.5, 2, 0.5, -1.5, 0.5, 2.5, 4, 3.5],
};

function buildSmoothEqPath(pts) {
  if (!pts.length) return '';
  if (pts.length === 1) return `M ${pts[0][0].toFixed(1)} ${pts[0][1].toFixed(1)}`;
  let d = `M ${pts[0][0].toFixed(1)} ${pts[0][1].toFixed(1)}`;
  for (let i = 0; i < pts.length - 1; i++) {
    const p0 = pts[Math.max(0, i - 1)];
    const p1 = pts[i];
    const p2 = pts[i + 1];
    const p3 = pts[Math.min(pts.length - 1, i + 2)];
    const cp1x = p1[0] + (p2[0] - p0[0]) / 6;
    const cp1y = p1[1] + (p2[1] - p0[1]) / 6;
    const cp2x = p2[0] - (p3[0] - p1[0]) / 6;
    const cp2y = p2[1] - (p3[1] - p1[1]) / 6;
    d += ` C ${cp1x.toFixed(1)} ${cp1y.toFixed(1)}, ${cp2x.toFixed(1)} ${cp2y.toFixed(1)}, ${p2[0].toFixed(1)} ${p2[1].toFixed(1)}`;
  }
  return d;
}

const LockIcon = ({ size = 12, className = 'lock-icon' }) => (
  <svg
    className={className}
    width={size}
    height={size}
    viewBox="0 0 16 16"
    fill="none"
    stroke="currentColor"
    strokeWidth="1.5"
    strokeLinecap="round"
    strokeLinejoin="round"
  >
    <rect x="3.2" y="7" width="9.6" height="6.8" rx="1.8" />
    <path d="M5.2 7V5a2.8 2.8 0 0 1 5.6 0v2" />
  </svg>
);

const AudioDockItem = ({ audio, popStyle, fgColor, dispatch }) => {
  const safeAudio = audio || {};
  const eqData = safeAudio.eq || {};
  const btDevices = Array.isArray(safeAudio.bt_devices) ? safeAudio.bt_devices : [];
  const outputs = Array.isArray(safeAudio.outputs) ? safeAudio.outputs : [];
  const curOutput = safeAudio.current_output || '';
  const activeBattery =
    typeof safeAudio.active_battery === 'number' ? safeAudio.active_battery : null;
  const bhInstalled = Boolean(safeAudio.blackhole_installed);
  const eqRunning = Boolean(eqData.running);
  const finding = safeAudio.finding || '';
  const micLocked = Boolean(safeAudio.mic_locked);

  const [preset, setPreset] = useState(eqData.preset || 'Standard');
  const [bands, setBands] = useState(
    Array.isArray(eqData.bands) && eqData.bands.length === 8 ? eqData.bands : [0, 0, 0, 0, 0, 0, 0, 0]
  );
  const [custom1, setCustom1] = useState(
    Array.isArray(eqData.custom1) && eqData.custom1.length === 8
      ? eqData.custom1
      : [3, 2, 2, -2.5, -1, 0.5, 4.5, 3]
  );
  const [custom2, setCustom2] = useState(
    Array.isArray(eqData.custom2) && eqData.custom2.length === 8
      ? eqData.custom2
      : [1.5, 1, 0, 1, 2, 1.5, 2.5, 2]
  );

  const svgRef = useRef(null);
  const dragBandRef = useRef(-1);
  const draggingRef = useRef(false);
  const sendTimerRef = useRef(null);
  const presetRef = useRef(preset);
  const bandsRef = useRef(bands);
  presetRef.current = preset;
  bandsRef.current = bands;

  useEffect(() => {
    if (draggingRef.current) return;
    if (eqData.preset) setPreset(eqData.preset);
    if (Array.isArray(eqData.bands) && eqData.bands.length === 8) setBands(eqData.bands);
    if (Array.isArray(eqData.custom1) && eqData.custom1.length === 8) setCustom1(eqData.custom1);
    if (Array.isArray(eqData.custom2) && eqData.custom2.length === 8) setCustom2(eqData.custom2);
  }, [eqData.preset, JSON.stringify(eqData.bands || []), JSON.stringify(eqData.custom1 || []), JSON.stringify(eqData.custom2 || [])]);

  const scheduleSendBands = (targetPreset, nextBands) => {
    if (sendTimerRef.current) window.clearTimeout(sendTimerRef.current);
    sendTimerRef.current = window.setTimeout(() => {
      sendTimerRef.current = null;
      const csv = nextBands.map((v) => Number(v).toFixed(1)).join(',');
      execAction(`audio-eq-bands ${sq(targetPreset)} ${sq(csv)}`);
    }, 80);
  };

  const W = 288;
  const H = 68;
  const PAD_X = 12;
  const PAD_Y = 8;
  const DB_RANGE = 8;

  const bandX = (idx) => PAD_X + (idx * (W - PAD_X * 2)) / 7;
  const dbToY = (db) => {
    const clamped = Math.max(-DB_RANGE, Math.min(DB_RANGE, Number(db) || 0));
    return PAD_Y + ((DB_RANGE - clamped) / (DB_RANGE * 2)) * (H - PAD_Y * 2);
  };
  const yToDb = (y) => {
    const ratio = (y - PAD_Y) / (H - PAD_Y * 2);
    const db = DB_RANGE - ratio * (DB_RANGE * 2);
    return Math.round(Math.max(-DB_RANGE, Math.min(DB_RANGE, db)) * 2) / 2;
  };

  const updateFromClientPos = (clientX, clientY, lockBandIdx) => {
    if (!svgRef.current) return;
    const rect = svgRef.current.getBoundingClientRect();
    if (!rect.width || !rect.height) return;
    const x = ((clientX - rect.left) / rect.width) * W;
    const y = ((clientY - rect.top) / rect.height) * H;
    let idx = lockBandIdx;
    if (idx < 0) {
      idx = Math.round(((x - PAD_X) / (W - PAD_X * 2)) * 7);
      idx = Math.max(0, Math.min(7, idx));
      dragBandRef.current = idx;
    }
    const nextDb = yToDb(y);
    const targetPreset =
      presetRef.current === 'Custom 1' || presetRef.current === 'Custom 2'
        ? presetRef.current
        : 'Custom 1';
    const nextBands = bandsRef.current.slice();
    nextBands[idx] = nextDb;

    setPreset(targetPreset);
    setBands(nextBands);
    if (targetPreset === 'Custom 1') setCustom1(nextBands);
    else setCustom2(nextBands);
    scheduleSendBands(targetPreset, nextBands);
  };

  useEffect(() => {
    const onMove = (e) => {
      if (!draggingRef.current) return;
      updateFromClientPos(e.clientX, e.clientY, dragBandRef.current);
    };
    const onUp = () => {
      draggingRef.current = false;
      dragBandRef.current = -1;
    };
    window.addEventListener('mousemove', onMove);
    window.addEventListener('mouseup', onUp);
    return () => {
      window.removeEventListener('mousemove', onMove);
      window.removeEventListener('mouseup', onUp);
      if (sendTimerRef.current) window.clearTimeout(sendTimerRef.current);
    };
  }, []);

  const handlePresetClick = (name) => {
    let nextBands;
    if (name === 'Custom 1') nextBands = custom1.slice();
    else if (name === 'Custom 2') nextBands = custom2.slice();
    else nextBands = (EQ_PRESET_VALUES[name] || EQ_PRESET_VALUES.Standard).slice();
    setPreset(name);
    setBands(nextBands);
    execAction(`audio-eq-preset ${sq(name)}`, dispatch, true);
  };

  const btConnected = btDevices.some((d) => d.connected);
  const btNamesLower = btDevices.map((d) => String(d.name || '').toLowerCase());
  const nonBtOutputs = outputs.filter((o) => btNamesLower.indexOf(String(o).toLowerCase()) === -1);
  const strokeColor = '#f4f5f8';

  const pts = bands.map((val, i) => [bandX(i), dbToY(val)]);
  const lineD = buildSmoothEqPath(pts);
  const areaD = `${lineD} L ${bandX(7).toFixed(1)} ${H} L ${bandX(0).toFixed(1)} ${H} Z`;

  let triggerMeta = '';
  if (activeBattery !== null) triggerMeta = `${activeBattery}%`;
  else if (eqRunning) triggerMeta = 'EQ';

  return (
    <div className="dock-item">
      <div className="popover-wrap popover-wrap-shift-left">
        <div className="popover-card popover-card-audio" style={popStyle}>
          <div className="card-header" style={{ marginBottom: 8 }}>
            <div className="title-wrap">
              <span className={`dot ${btConnected ? 'dot-live' : eqRunning ? 'dot-warn' : ''}`} />
              <span className="title" style={{ maxWidth: 360, overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
                {safeAudio.active_device || 'Audio'}
              </span>
            </div>
            <div className="btn-group">
              {activeBattery !== null && (
                <span className="batt-pill" title="Batería reportada por macOS">
                  <span className="batt-icon">
                    <span
                      className={`batt-fill ${activeBattery <= 20 ? 'batt-fill-low' : ''}`}
                      style={{ width: `${Math.max(8, activeBattery)}%` }}
                    />
                  </span>
                  {activeBattery}%
                </span>
              )}
              <button
                className="ghost ghost-icon"
                title="Actualizar dispositivos de audio"
                onClick={() => execAction('force-refresh audio', dispatch, true)}
              >
                ↻
              </button>
            </div>
          </div>

          <div className="pop-cols pop-cols-audio">
            <div className="pop-col">
              <div className="audio-list">
                {btDevices.filter((d) => d.connected).map((d) => {
                  const isOut = String(curOutput).toLowerCase() === String(d.name).toLowerCase();
                  return (
                    <div
                      key={d.address}
                      className={`audio-row ${isOut ? 'audio-row-active' : ''}`}
                      title="Clic para usar como salida de audio"
                      onClick={() => execAction(`audio-set-output ${sq(d.name)}`, dispatch, true)}
                    >
                      <div className="audio-row-left">
                        <span className="dot dot-live" />
                        <span className="audio-row-name">{d.name}</span>
                      </div>
                      <div className="audio-row-right">
                        {typeof d.battery === 'number' && (
                          <span className="audio-batt-mini">{d.battery}%</span>
                        )}
                        <button
                          className="audio-mini-btn"
                          title="Desconectar Bluetooth"
                          onClick={(e) => {
                            e.stopPropagation();
                            execAction(`audio-bt-disconnect ${sq(d.address)}`, dispatch, true);
                          }}
                        >
                          Desconectar
                        </button>
                      </div>
                    </div>
                  );
                })}

                {nonBtOutputs.map((outName) => {
                  const isOut = String(curOutput).toLowerCase() === String(outName).toLowerCase();
                  return (
                    <div
                      key={outName}
                      className={`audio-row ${isOut ? 'audio-row-active' : ''}`}
                      title="Clic para usar como salida de audio"
                      onClick={() => execAction(`audio-set-output ${sq(outName)}`, dispatch, true)}
                    >
                      <div className="audio-row-left">
                        <span className={`dot ${isOut ? 'dot-live' : ''}`} />
                        <span className="audio-row-name">{outName}</span>
                      </div>
                      <div className="audio-row-right">
                        {isOut && <span className="audio-batt-mini">Activa</span>}
                      </div>
                    </div>
                  );
                })}

                {btDevices.filter((d) => !d.connected).map((d) => (
                  <div
                    key={d.address}
                    className="audio-row"
                    onClick={() => execAction(`audio-bt-connect ${sq(d.address)} ${sq(d.name)}`, dispatch, true)}
                  >
                    <div className="audio-row-left">
                      <span className="dot" />
                      <span className="audio-row-name audio-row-name-muted">{d.name}</span>
                    </div>
                    <div className="audio-row-right">
                      <button
                        className="audio-mini-btn"
                        title="Conectar dispositivo Bluetooth"
                        onClick={(e) => {
                          e.stopPropagation();
                          execAction(`audio-bt-connect ${sq(d.address)} ${sq(d.name)}`, dispatch, true);
                        }}
                      >
                        Conectar
                      </button>
                    </div>
                  </div>
                ))}
              </div>

              <div className="audio-mic-row">
                <span className="hw-label" style={{ fontSize: 10.8, opacity: 0.78 }}>
                  Micrófono MacBook
                </span>
                <button
                  className={`audio-mini-btn ${micLocked ? 'audio-mini-btn-dark' : ''}`}
                  title="Fijar micrófono interno para evitar caída a 16 kHz en Bluetooth"
                  onClick={() => execAction('audio-toggle-mic', dispatch, true)}
                >
                  {micLocked ? 'Fijo' : 'Auto'}
                </button>
              </div>

              <div className="find-row">
                <span className="hw-label" style={{ fontSize: 10.8, opacity: 0.78 }}>
                  Encontrar
                </span>
                <div className="find-btns">
                  {finding ? (
                    <button
                      className="audio-mini-btn audio-mini-btn-dark"
                      onClick={() => execAction('audio-find-buds stop', dispatch, true)}
                    >
                      Detener ({finding === 'left' ? 'Izq' : finding === 'right' ? 'Der' : 'Ambos'})
                    </button>
                  ) : (
                    <>
                      <button
                        className="audio-mini-btn"
                        title="Emitir tono solo en auricular izquierdo"
                        onClick={() => execAction('audio-find-buds left', dispatch, true)}
                      >
                        Izq
                      </button>
                      <button
                        className="audio-mini-btn"
                        title="Emitir tono solo en auricular derecho"
                        onClick={() => execAction('audio-find-buds right', dispatch, true)}
                      >
                        Der
                      </button>
                      <button
                        className="audio-mini-btn"
                        title="Emitir tono en ambos auriculares"
                        onClick={() => execAction('audio-find-buds both', dispatch, true)}
                      >
                        Ambos
                      </button>
                    </>
                  )}
                </div>
              </div>
            </div>

            <div className="pop-vsep" />

            <div className="pop-col">
              <div className="audio-section audio-section-col">
                <div className="audio-sec-head">
                  <span className="audio-sec-title">Ecualizador</span>
                  {bhInstalled ? (
                    <button
                      className={`audio-mini-btn ${eqRunning ? 'audio-mini-btn-dark' : ''}`}
                      title="Activar/desactivar ecualizador global vía BlackHole 2ch"
                      onClick={() => execAction('audio-eq-toggle', dispatch, true)}
                    >
                      EQ Global: {eqRunning ? 'ON' : 'OFF'}
                    </button>
                  ) : (
                    <button
                      className="audio-mini-btn"
                      title="Abre Kitty para instalar el driver virtual BlackHole 2ch"
                      onClick={() => execAction('audio-install-blackhole')}
                    >
                      Instalar BlackHole 2ch
                    </button>
                  )}
                </div>

                <div className="eq-preset-grid">
                  {EQ_PRESET_NAMES.map((name) => (
                    <button
                      key={name}
                      className={`eq-pill ${preset === name ? 'eq-pill-active' : ''}`}
                      onClick={() => handlePresetClick(name)}
                    >
                      {name}
                    </button>
                  ))}
                </div>

                <div className="eq-svg-wrap">
                  <svg
                    ref={svgRef}
                    width="100%"
                    viewBox={`0 0 ${W} ${H}`}
                    style={{ display: 'block' }}
                    onMouseDown={(e) => {
                      e.preventDefault();
                      draggingRef.current = true;
                      updateFromClientPos(e.clientX, e.clientY, -1);
                    }}
                  >
                    <defs>
                      <linearGradient id="seqEqFill" x1="0" y1="0" x2="0" y2="1">
                        <stop offset="0%" stopColor={strokeColor} stopOpacity="0.26" />
                        <stop offset="100%" stopColor={strokeColor} stopOpacity="0.02" />
                      </linearGradient>
                    </defs>
                    <line
                      x1={PAD_X}
                      y1={H / 2}
                      x2={W - PAD_X}
                      y2={H / 2}
                      stroke={strokeColor}
                      strokeOpacity="0.14"
                      strokeWidth="1"
                      strokeDasharray="2 3"
                    />
                    {EQ_LABELS.map((lbl, i) => (
                      <line
                        key={lbl}
                        x1={bandX(i)}
                        y1={PAD_Y - 2}
                        x2={bandX(i)}
                        y2={H - PAD_Y + 4}
                        stroke={strokeColor}
                        strokeOpacity="0.1"
                        strokeWidth="1"
                      />
                    ))}
                    <path d={areaD} fill="url(#seqEqFill)" />
                    <path
                      d={lineD}
                      fill="none"
                      stroke={strokeColor}
                      strokeWidth="1.8"
                      strokeLinecap="round"
                      strokeLinejoin="round"
                      opacity="0.82"
                    />
                    {pts.map((p, i) => (
                      <circle
                        key={i}
                        cx={p[0]}
                        cy={p[1]}
                        r="3.8"
                        fill="#edeef2"
                        stroke={strokeColor}
                        strokeWidth="1.7"
                      />
                    ))}
                  </svg>
                  <div className="eq-freq-row">
                    {EQ_LABELS.map((lbl) => (
                      <span key={lbl}>{lbl}</span>
                    ))}
                  </div>
                  <div className="eq-range-row">
                    <span>Baja</span>
                    <span>Media</span>
                    <span>Alta</span>
                  </div>
                </div>

                {!bhInstalled && (
                  <div className="eq-hint">
                    Instala BlackHole 2ch (requiere tu contraseña en Kitty) para aplicar este EQ a todo el audio de macOS.
                  </div>
                )}
                {bhInstalled && eqData.mic_denied && (
                  <div className="eq-hint">
                    Permite acceso al Micrófono para SequoiaEQ en Ajustes → Privacidad → Micrófono.
                  </div>
                )}
              </div>
            </div>
          </div>
        </div>
      </div>
      <div className="dock-trigger">
        <span className={`dot ${btConnected ? 'dot-live' : eqRunning ? 'dot-warn' : ''}`} />
        <span>Audio</span>
        {triggerMeta && <span className="dock-meta">{triggerMeta}</span>}
      </div>
    </div>
  );
};

export const render = ({ output, error, dispatch }) => {
  if (error) {
    return (
      <div className="dock-bar">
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
      <div className="dock-bar">
        <span className="dock-trigger">Sequoia · Cargando…</span>
      </div>
    );
  }

  return <SequoiaDock data={data} dispatch={dispatch} />;
};

const WeatherMiniChart = ({ weather }) => {
  if (!weather || !weather.ok) return null;
  const pts = Array.isArray(weather.hourly) ? weather.hourly.slice(0, 12) : [];
  const W = 250;
  const H = 36;
  const temps = pts.map((p) => Number(p.temp) || 0);
  const minT = temps.length ? Math.min(...temps) : 0;
  const maxT = temps.length ? Math.max(...temps) : 1;
  const span = Math.max(1, maxT - minT);

  const svgPts = pts
    .map((p, i) => {
      const x = pts.length > 1 ? (i / (pts.length - 1)) * W : W / 2;
      const y = 6 + (1 - ((Number(p.temp) || 0) - minT) / span) * (H - 12);
      return `${x.toFixed(1)},${y.toFixed(1)}`;
    })
    .join(' ');

  return (
    <div className="weather-box">
      <div className="weather-hdr">
        <div className="title-wrap">
          <span className="weather-temp">{Math.round(weather.temp_c)}°</span>
          <span className="subtitle">{weather.condition} · {weather.city}</span>
        </div>
        <span className="muted tabular">
          ☀ {weather.sunrise} · ☾ {weather.sunset}
        </span>
      </div>
      {pts.length >= 2 && (
        <div>
          <svg viewBox={`0 0 ${W} ${H}`} style={{ width: '100%', height: 34, display: 'block' }}>
            {pts.map((p, i) => {
              const pr = Number(p.precip_pct) || 0;
              if (pr <= 0) return null;
              const x = (i / (pts.length - 1)) * W;
              const bh = Math.max(2, (pr / 100) * 14);
              return (
                <rect
                  key={i}
                  x={x - 3}
                  y={H - bh}
                  width={6}
                  height={bh}
                  rx={1.5}
                  fill="rgba(96, 165, 250, 0.35)"
                />
              );
            })}
            <polyline
              fill="none"
              stroke="rgba(244, 245, 248, 0.78)"
              strokeWidth="1.4"
              strokeLinecap="round"
              strokeLinejoin="round"
              points={svgPts}
            />
          </svg>
          <div style={{ display: 'flex', justifyContent: 'space-between', fontSize: 9.2, opacity: 0.48 }}>
            <span>{pts[0].hour} · {Math.round(pts[0].temp)}°</span>
            <span>{pts[Math.floor(pts.length / 2)].hour} · {Math.round(pts[Math.floor(pts.length / 2)].temp)}°</span>
            <span>{pts[pts.length - 1].hour} · {Math.round(pts[pts.length - 1].temp)}°</span>
          </div>
        </div>
      )}
    </div>
  );
};

const FEATURE_TOGGLES = [
  { key: 'solar_clock', label: 'Reloj solar' },
  { key: 'audio_clock', label: 'Bohr audio' },
  { key: 'dynamic_island', label: 'Dynamic Island' },
  { key: 'workspaces_pill', label: 'Workspaces' },
  { key: 'weather_widget', label: 'Clima' },
  { key: 'focus_unified', label: 'Focus integral' },
  { key: 'showcase_mode', label: 'Showcase' },
  { key: 'quiet_mode', label: 'Silencio' },
  { key: 'ui_sounds', label: 'Sonidos' },
  { key: 'idle_inhibit', label: 'Caffeinate' },
];

const SequoiaDock = ({ data, dispatch }) => {
  const [dismissedIsland, setDismissedIsland] = useState(null);

  const theme = data.theme || {};
  const features = data.features || {};
  const weather = data.weather || { ok: false };
  const workspaces = data.workspaces || { available: false, focused: '1', occupied: [] };
  const privacy = data.privacy || {};
  const appearance = data.appearance || { presets: [], wallpapers: [] };
  const clockTools = data.clock_tools || {
    active_tab: 'pomodoro',
    timer: { remaining_fmt: '10:00', running: false, finished: false, duration: 600 },
    stopwatch: { elapsed_fmt: '00:00', running: false, laps: [] },
  };
  const island = data.island && data.island.id !== dismissedIsland ? data.island : null;

  const dockStyle = {
    color: '#f4f5f8',
  };
  const popStyle = {
    backgroundColor: 'rgba(10, 11, 16, 0.91)',
    color: '#f4f5f8',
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
  const netSpeed = hw.net_speed || {};
  const speedtest = netSpeed.speedtest || null;
  const speedtestRunning = Boolean(speedtest && speedtest.running);
  const hasSpeedtestResult = Boolean(speedtest && !speedtestRunning && speedtest.dl_mbps > 0);
  const disk = hw.disk || { used_gb: 0, total_gb: 0, free_gb: 0, pct: 0 };
  const midiConnected = (hw.midi || []).length > 0;
  const serialConnected = (hw.serial || []).length > 0;
  const hwConnected = midiConnected || serialConnected;
  const anyRepoDirty = repos.some((r) => r.dirty > 0 || r.ahead > 0);
  const agendaCount = (cal.events || []).length + (tasks.open_total || 0);
  const lock = pomo.social_lock || {};
  const lockActive = Boolean(lock.active);
  const lockReasonLabel =
    lock.reason === 'manual' ? 'Manual' : lock.reason === 'pomodoro' ? 'Pomodoro' : 'Inactivo';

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

  const activeTab = clockTools.active_tab || 'pomodoro';
  const timerTool = clockTools.timer || { remaining_fmt: '10:00', running: false, duration: 600 };
  const swTool = clockTools.stopwatch || { elapsed_fmt: '00:00', running: false, laps: [] };
  const focusActive = Boolean(features.focus_active);
  const hasPrivacyDot =
    Boolean(privacy.mic) ||
    Boolean(privacy.screen) ||
    Boolean(privacy.idle_inhibit) ||
    Boolean(features.showcase_mode);

  return (
    <div className="dock-stack">
      {island && (
        <div className="island-pill">
          <span
            className={`dot ${
              island.level === 'warn' ? 'dot-warn' : island.level === 'live' ? 'dot-live' : ''
            }`}
          />
          <span className="island-title">{island.title}</span>
          {island.meta && <span className="island-meta">{island.meta}</span>}
          {island.action && island.action_label && (
            <button
              className="ghost"
              style={{ fontSize: 10.5, padding: '2px 7px' }}
              onClick={() => execAction(island.action, dispatch, true)}
            >
              {island.action_label}
            </button>
          )}
          <button
            className="island-close"
            title="Ocultar aviso"
            onClick={() => setDismissedIsland(island.id)}
          >
            ×
          </button>
          {typeof island.progress === 'number' && (
            <div className="island-progress">
              <div
                className="island-progress-fill"
                style={{ width: `${Math.round(Math.max(0, Math.min(1, island.progress)) * 100)}%` }}
              />
            </div>
          )}
        </div>
      )}

      <div className="dock-bar" style={dockStyle}>
        {features.workspaces_pill !== false && workspaces.available && (
          <div style={{ display: 'inline-flex', alignItems: 'center' }}>
            <div className="ws-strip">
              {(workspaces.occupied || []).slice(0, 6).map((ws) => (
                <button
                  key={ws}
                  className={`ws-btn ${workspaces.focused === ws ? 'ws-btn-active' : ''}`}
                  title={`Workspace ${ws}`}
                  onClick={() => execAction(`workspace-go ${sq(ws)}`, dispatch, true)}
                >
                  {ws}
                </button>
              ))}
            </div>
            {hasPrivacyDot && (
              <div className="priv-dots">
                {privacy.mic && <span className="priv-dot priv-mic" title="Micrófono activo" />}
                {privacy.screen && <span className="priv-dot priv-screen" title="Pantalla capturada" />}
                {privacy.idle_inhibit && <span className="priv-dot priv-idle" title="Caffeinate activo" />}
                {features.showcase_mode && <span className="priv-dot priv-showcase" title="Showcase Mode (privacidad)" />}
              </div>
            )}
            <span className="dock-sep" style={{ margin: '0 4px' }} />
          </div>
        )}

      {/* 1. ENFOQUE */}
      <div className="dock-item">
        <div className="popover-wrap">
          <div className="popover-card popover-card-narrow" style={popStyle}>
            <div className="card-header">
              <div className="title-wrap">
                <span className={`dot ${pomo.running || focusActive ? 'dot-live' : ''}`} />
                <span className="title">Enfoque</span>
                {phaseSub && activeTab === 'pomodoro' && <span className="subtitle">{phaseSub}</span>}
              </div>
              <div className="clock-right">
                <div className="clock-time">{clock.time}</div>
                <div className="clock-date">{clock.date}</div>
              </div>
            </div>

            <div className="tab-bar">
              <button
                className={`tab-btn ${activeTab === 'pomodoro' ? 'tab-btn-active' : ''}`}
                onClick={() => execAction('clock-tab pomodoro', dispatch, true)}
              >
                Pomodoro
              </button>
              <button
                className={`tab-btn ${activeTab === 'timer' ? 'tab-btn-active' : ''}`}
                onClick={() => execAction('clock-tab timer', dispatch, true)}
              >
                Timer
              </button>
              <button
                className={`tab-btn ${activeTab === 'stopwatch' ? 'tab-btn-active' : ''}`}
                onClick={() => execAction('clock-tab stopwatch', dispatch, true)}
              >
                Crono
              </button>
            </div>

            {activeTab === 'pomodoro' && (
              <div>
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
                    <button className="pill-primary" onClick={() => execAction('pomo-toggle', dispatch, true)}>
                      {pomo.running ? '⏸ Pausar' : '▶ Iniciar'}
                    </button>
                    <button
                      className="ghost ghost-icon"
                      title="Siguiente fase"
                      onClick={() => execAction('pomo-skip', dispatch, true)}
                    >
                      ⏭
                    </button>
                    <button
                      className="ghost ghost-icon"
                      title="Reiniciar"
                      onClick={() => execAction('pomo-reset', dispatch, true)}
                    >
                      ↺
                    </button>
                  </div>
                  <div className="btn-group">
                    <button
                      className={`ghost ${focusActive ? 'ghost-active' : ''}`}
                      title="Focus Mode integral (Alt+Z)"
                      onClick={() => execAction('focus-toggle', dispatch, true)}
                    >
                      Focus
                    </button>
                    <button
                      className={`ghost ${pomo.reading_mode ? 'ghost-active' : ''}`}
                      title="Alternar escala de grises"
                      onClick={() => execAction('toggle-reading', dispatch, true)}
                    >
                      E-Ink
                    </button>
                  </div>
                </div>
              </div>
            )}

            {activeTab === 'timer' && (
              <div>
                <div className="pomo-main">
                  <div className="pomo-timer">{timerTool.remaining_fmt}</div>
                  <div className="btn-group" style={{ flexWrap: 'wrap', justifyContent: 'flex-end', maxWidth: 132 }}>
                    {[300, 600, 900, 1500, 2700].map((sec) => (
                      <button
                        key={sec}
                        className={`ghost ${timerTool.duration === sec ? 'ghost-active' : ''}`}
                        style={{ fontSize: 10, padding: '2px 5px' }}
                        onClick={() => execAction(`timer-set ${sec}`, dispatch, true)}
                      >
                        {sec / 60}m
                      </button>
                    ))}
                  </div>
                </div>
                <div className="controls">
                  <div className="btn-group">
                    <button className="pill-primary" onClick={() => execAction('timer-toggle', dispatch, true)}>
                      {timerTool.running ? '⏸ Pausar' : '▶ Iniciar'}
                    </button>
                    <button
                      className="ghost ghost-icon"
                      title="Reiniciar timer"
                      onClick={() => execAction('timer-reset', dispatch, true)}
                    >
                      ↺
                    </button>
                  </div>
                  <button
                    className={`ghost ${features.idle_inhibit ? 'ghost-active' : ''}`}
                    title="Mantener pantalla encendida (caffeinate)"
                    onClick={() => execAction('idle-toggle', dispatch, true)}
                  >
                    Cafeína
                  </button>
                </div>
              </div>
            )}

            {activeTab === 'stopwatch' && (
              <div>
                <div className="pomo-main">
                  <div className="pomo-timer">{swTool.elapsed_fmt}</div>
                </div>
                <div className="controls">
                  <div className="btn-group">
                    <button className="pill-primary" onClick={() => execAction('sw-toggle', dispatch, true)}>
                      {swTool.running ? '⏸ Pausar' : '▶ Iniciar'}
                    </button>
                    <button className="ghost" onClick={() => execAction('sw-lap', dispatch, true)}>
                      Vuelta
                    </button>
                    <button
                      className="ghost ghost-icon"
                      title="Reiniciar cronómetro"
                      onClick={() => execAction('sw-reset', dispatch, true)}
                    >
                      ↺
                    </button>
                  </div>
                </div>
                {(swTool.laps || []).length > 0 && (
                  <div className="lap-list">
                    {swTool.laps.slice(0, 4).map((l, idx) => (
                      <div key={idx} style={{ display: 'flex', justifyContent: 'space-between' }}>
                        <span>Vuelta {swTool.laps.length - idx}</span>
                        <span>{l}</span>
                      </div>
                    ))}
                  </div>
                )}
              </div>
            )}

            <div className="lock-bar">
              <div className="lock-left">
                <LockIcon />
                <span className={`dot ${lockActive ? 'dot-live' : ''}`} />
                <span className="hw-label" style={{ fontSize: 11 }}>Lock</span>
                <span className="lock-meta">
                  {lockReasonLabel}
                  {lock.blocked_today > 0 ? ` · ${lock.blocked_today}` : ''}
                </span>
              </div>
              <div className="btn-group">
                <button
                  className={`ghost ${features.idle_inhibit ? 'ghost-active' : ''}`}
                  style={{ fontSize: 10, padding: '3px 6px' }}
                  title="Caffeinate (evita que la pantalla se duerma)"
                  onClick={() => execAction('idle-toggle', dispatch, true)}
                >
                  ☕
                </button>
                <button
                  className={`ghost ${lock.link_pomodoro ? 'ghost-active' : ''}`}
                  style={{ fontSize: 10, padding: '3px 7px' }}
                  title="Activar automáticamente en sesiones de Pomodoro"
                  onClick={() => execAction('lock-link-toggle', dispatch, true)}
                >
                  Pomo
                </button>
                <button
                  className={`ghost ${lock.manual_lock ? 'ghost-active' : ''}`}
                  style={{ fontSize: 10, padding: '3px 7px' }}
                  title="Modo Lock manual en Chrome (Alt+B)"
                  onClick={() => execAction('lock-toggle', dispatch, true)}
                >
                  {lock.manual_lock ? 'ON' : 'OFF'}
                </button>
              </div>
            </div>
            <div className="lock-sites">
              Chrome: Facebook · Instagram · LinkedIn · TikTok
            </div>
          </div>
        </div>
        <div className="dock-trigger">
          <span className={`dot ${pomo.running || focusActive ? 'dot-live' : ''}`} />
          <span>Enfoque</span>
          {lockActive && <LockIcon size={11} className="lock-icon" />}
          {pomo.running && <span className="dock-meta">{pomo.remaining_fmt}</span>}
        </div>
      </div>

      {/* 2. AGENDA Y DIARIO */}
      <div className="dock-item">
        <div className="popover-wrap">
          <div className="popover-card popover-card-wide-sm" style={popStyle}>
            <div className="card-header" style={{ marginBottom: 8 }}>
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
                  onClick={() => execAction('force-refresh calendar', dispatch, true)}
                >
                  ↻
                </button>
              </div>
            </div>

            <div className="pop-cols">
              <div className="pop-col">
                <div className="sub-header">
                  <span className="sub-title">Eventos</span>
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
              </div>

              <div className="pop-vsep" />

              <div className="pop-col">
                <div className="sub-header">
                  <span className="sub-title">
                    Diario
                    <span className="muted tabular" style={{ fontWeight: 400, marginLeft: 6 }}>
                      {tasks.open_total || 0} pendientes
                    </span>
                  </span>
                  <div className="btn-group">
                    <button className="ghost" title="Captura rápida (Alt+Shift+N)" onClick={() => execAction('quick-note')}>
                      + Rápida
                    </button>
                    <button className="ghost" onClick={() => execAction('open-daily-note')}>
                      Abrir
                    </button>
                  </div>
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

                {features.weather_widget !== false && <WeatherMiniChart weather={weather} />}
              </div>
            </div>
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
                  onClick={() => execAction('force-refresh geometry', dispatch, true)}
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
          <div className={`popover-card ${kandly.online ? 'popover-card-wide-sm' : 'popover-card-narrow'}`} style={popStyle}>
            <div className="card-header" style={{ marginBottom: 8 }}>
              <div className="title-wrap">
                <span className={`dot ${kandly.online ? 'dot-live' : ''}`} />
                <span className="title">Kandly</span>
                {kandly.online && (
                  <span className="subtitle">{Math.round(kandlyWorker.rss_mb || 0)} MB</span>
                )}
              </div>
              <div className="hdr-actions">
                <button
                  className="ghost ghost-icon"
                  title="Actualizar Kandly"
                  onClick={() => execAction('force-refresh kandly', dispatch, true)}
                >
                  ↻
                </button>
              </div>
            </div>

            {kandly.online ? (
              <div className="pop-cols">
                <div className="pop-col">
                  <div className="stat-row" style={{ marginBottom: 4 }}>
                    <div>
                      <span className="stat-main">{kandlyFsrs.due_today || 0}</span>
                      <span className="stat-unit"> pendientes FSRS</span>
                    </div>
                    <span className="muted tabular">
                      {kandlyFsrs.streak_days || 0} d · {kandlyFsrs.pending_hypercorrections || 0} HC
                    </span>
                  </div>

                  <div className="muted" style={{ fontSize: 11, marginBottom: 8 }}>
                    {kandlyIpad.bridge_connected
                      ? 'iPad en vivo (Apple Pencil listo)'
                      : kandlyIpad.connected_recently
                      ? `iPad activo (${kandlyIpad.last_client_ip || 'LAN'})`
                      : kandly.bonjour?.active
                      ? 'Bonjour _kandly._tcp · esperando iPad'
                      : 'Solo local (:8765)'}
                  </div>

                  <div className="controls" style={{ marginBottom: 2 }}>
                    <div className="btn-group">
                      <button
                        className="pill-primary pill-compact"
                        title="Abrir Kandly en el navegador (http://127.0.0.1:8765)"
                        onClick={() => execAction('kandly-open-web')}
                      >
                        Abrir Web
                      </button>
                      <button
                        className="ghost"
                        title="Mostrar código QR para conectar tu iPad"
                        onClick={() => execAction('kandly-show-qr')}
                      >
                        QR iPad
                      </button>
                      <button
                        className="ghost"
                        title="Recortar ecuación offline (Alt+M)"
                        onClick={() => execAction('kandly-snip')}
                      >
                        Snip
                      </button>
                    </div>
                  </div>

                  <div className="hairline" />

                  <div className="geom-actions" style={{ marginTop: 0, justifyContent: 'space-between', marginLeft: 0 }}>
                    <span className="muted" style={{ fontSize: 11 }}>
                      {kandlyLoaded.length > 0
                        ? `En RAM: ${kandlyLoaded.join(', ')}`
                        : 'Modelos descargados'}
                    </span>
                    <button
                      className="ghost"
                      onClick={() => execAction('kandly-unload-models', dispatch, true)}
                    >
                      Liberar RAM
                    </button>
                  </div>
                </div>

                <div className="pop-vsep" />

                <div className="pop-col">
                  <div className="sub-header">
                    <span className="sub-title">Cuadernos</span>
                  </div>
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
                </div>
              </div>
            ) : (
              <div>
                <div className="muted" style={{ marginBottom: 8 }}>
                  Worker local inactivo en 127.0.0.1:8765
                </div>
                <div className="btn-group">
                  <button
                    className="pill-primary pill-compact"
                    onClick={() => execAction('kandly-start-server', dispatch, true)}
                  >
                    Iniciar daemon
                  </button>
                  <button
                    className="ghost"
                    title="Abrir Kandly en el navegador (http://127.0.0.1:8765)"
                    onClick={() => execAction('kandly-open-web')}
                  >
                    Abrir Web
                  </button>
                  <button
                    className="ghost"
                    title="Mostrar código QR para conectar tu iPad"
                    onClick={() => execAction('kandly-show-qr')}
                  >
                    QR iPad
                  </button>
                </div>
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
          <div className="popover-card popover-card-wide" style={popStyle}>
            <div className="card-header" style={{ marginBottom: 8 }}>
              <div className="title-wrap">
                <span className="title">GitHub</span>
                <span className="subtitle">@{gh.user || 'AngelGab3'}</span>
              </div>
              <button
                className="ghost ghost-icon"
                title="Actualizar GitHub y repos"
                onClick={() => execAction('force-refresh github', dispatch, true)}
              >
                ↻
              </button>
            </div>

            <div className="pop-cols">
              <div className="pop-col">
                <div className="stat-row" style={{ marginBottom: 0 }}>
                  <div>
                    <span className="stat-main">{gh.total}</span>
                    <span className="stat-unit"> contribuciones</span>
                  </div>
                  <span className="muted tabular">{gh.streak} d racha</span>
                </div>

                {weeks.length > 0 && (
                  <div className="heatmap-wrap" style={{ marginBottom: 0 }}>
                    <svg
                      viewBox={`0 0 ${svgW} ${svgH}`}
                      style={{ width: '100%', height: 'auto', maxWidth: svgW }}
                    >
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
              </div>

              <div className="pop-vsep" />

              <div className="pop-col">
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
        </div>
        <div className="dock-trigger">
          {anyRepoDirty && <span className="dot dot-warn" />}
          <span>GitHub</span>
        </div>
      </div>

      {/* 5. AUDIO (Bluetooth + Global EQ) */}
      <AudioDockItem audio={data.audio} popStyle={popStyle} fgColor="#f4f5f8" dispatch={dispatch} />

      {/* 6. DISPOSITIVOS Y SISTEMA */}
      <div className="dock-item">
        <div className="popover-wrap popover-wrap-right">
          <div className="popover-card popover-card-wide" style={popStyle}>
            <div className="card-header" style={{ marginBottom: 8 }}>
              <span className="title">Dispositivos y Sistema</span>
              <button
                className="ghost ghost-icon"
                title="Actualizar dispositivos"
                onClick={() => execAction('force-refresh hardware', dispatch, true)}
              >
                ↻
              </button>
            </div>

            <div className="pop-cols pop-cols-sys">
              <div className="pop-col">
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

                <div className="row" style={hasSpeedtestResult ? { borderBottom: 'none', paddingBottom: 3 } : undefined}>
                  <div className="hw-left">
                    <span className={`dot ${speedtestRunning ? 'dot-warn' : net.ip ? 'dot-live' : ''}`} />
                    <span className="hw-label">Veloc.</span>
                    <span className={`hw-val ${net.ip ? 'mono' : 'hw-val-muted'}`} style={{ fontSize: 10.5 }}>
                      {speedtestRunning
                        ? 'Midiendo…'
                        : net.ip
                        ? `↓ ${netSpeed.rx_text || '0 B/s'} · ↑ ${netSpeed.tx_text || '0 B/s'}`
                        : 'Sin red'}
                    </span>
                  </div>
                  {net.ip && !speedtestRunning && (
                    <button
                      className="net-test-btn"
                      title="Medir velocidad real (networkQuality)"
                      onClick={() => execAction('net-speedtest', dispatch, true)}
                    >
                      Test
                    </button>
                  )}
                </div>
                {hasSpeedtestResult && (
                  <div className="speed-sub mono">
                    Test {speedtest.updated_at}: ↓ {speedtest.dl_mbps} · ↑ {speedtest.ul_mbps} Mbps · {speedtest.rtt_ms} ms
                  </div>
                )}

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

                <div className="row">
                  <div className="hw-left">
                    <span className="dot dot-live" />
                    <span className="hw-label">Aspire</span>
                    <span className="hw-val">tesla@Aspire</span>
                  </div>
                  <div className="btn-group">
                    <button
                      className="ghost"
                      title="Abrir terminal SSH en tesla@Aspire (LAN o Tailscale)"
                      onClick={() => execAction('aspire-ssh')}
                    >
                      SSH
                    </button>
                    <button
                      className="pill-primary pill-compact"
                      title="Compartir / detener pantalla secundaria en Acer Aspire"
                      onClick={() => execAction('aspire-screen-toggle')}
                    >
                      Pantalla
                    </button>
                  </div>
                </div>

                {(compute.active_tools || []).length > 0 && (
                  <div className="tools-line">
                    Activo: {compute.active_tools.join(' · ')}
                  </div>
                )}
              </div>

              <div className="pop-vsep" />

              <div className="pop-col">
                <CaffeineMonitor compute={compute} disk={disk} theme={theme} />
              </div>
            </div>
          </div>
        </div>
        <div className="dock-trigger">
          <span className={`dot ${hwConnected ? 'dot-live' : ''}`} />
          <span>Sistema</span>
          <span className="dock-meta">
            {compute.cpu_pct || 0}%
            {compute.cpu_temp_c != null ? ` · ${Math.round(compute.cpu_temp_c)}°` : ''}
          </span>
        </div>
      </div>

      <span className="dock-sep" />
      {features.weather_widget !== false && weather.ok && (
        <span className="dock-temp">{Math.round(weather.temp_c)}°</span>
      )}
      <span className="dock-clock">{clock.time}</span>

      {/* 7. ESTILO Y FUNCIONES */}
      <div className="dock-item">
        <div className="popover-wrap popover-wrap-right">
          <div className="popover-card" style={{ ...popStyle, width: 356 }}>
            <div className="card-header" style={{ marginBottom: 8 }}>
              <span className="title">Estilo y Funciones</span>
              <div className="btn-group">
                <button
                  className="ghost"
                  title="Diagnóstico del sistema"
                  onClick={() => execAction('run-doctor')}
                >
                  Doctor
                </button>
                <button
                  className="ghost"
                  title="Historial de portapapeles (Alt+C)"
                  onClick={() => execAction('clip-history')}
                >
                  Clip
                </button>
                <button
                  className="ghost"
                  title="Nota rápida (Alt+Shift+N)"
                  onClick={() => execAction('quick-note')}
                >
                  + Nota
                </button>
              </div>
            </div>

            <div className="sub-title" style={{ marginBottom: 6 }}>Temas curados</div>
            <div className="theme-grid">
              {(appearance.presets || []).map((p) => {
                const active = appearance.active_theme === p.id;
                return (
                  <button
                    key={p.id}
                    className={`theme-chip ${active ? 'theme-chip-active' : ''}`}
                    title={`Aplicar tema ${p.label}`}
                    onClick={() => execAction(`theme-apply ${sq(p.id)}`, dispatch, true)}
                  >
                    <span className="theme-swatch" style={{ background: p.bg }}>
                      <span className="theme-swatch-dot" style={{ background: p.accent }} />
                    </span>
                    <span style={{ whiteSpace: 'nowrap', overflow: 'hidden', textOverflow: 'ellipsis', maxWidth: '100%' }}>
                      {p.label.split(' ')[0]}
                    </span>
                  </button>
                );
              })}
            </div>

            {(appearance.wallpapers || []).length > 0 && (
              <div style={{ marginBottom: 10 }}>
                <div className="sub-title" style={{ marginBottom: 4 }}>Wallpapers</div>
                <div className="wall-strip">
                  {appearance.wallpapers.slice(0, 6).map((w) => (
                    <button
                      key={w.path}
                      className={`ghost ${w.active ? 'ghost-active' : ''}`}
                      style={{ fontSize: 10, padding: '2px 7px' }}
                      onClick={() => execAction(`wallpaper-set ${sq(w.path)}`, dispatch, true)}
                    >
                      {String(w.name).replace(/^\d+_/, '').replace(/\.(png|jpg|jpeg|webp)$/i, '').slice(0, 18)}
                    </button>
                  ))}
                </div>
              </div>
            )}

            <div className="sub-title" style={{ marginBottom: 6 }}>Módulos (activar / descartar)</div>
            <div className="toggle-grid">
              {FEATURE_TOGGLES.map((item) => {
                const on = Boolean(features[item.key]);
                return (
                  <button
                    key={item.key}
                    className={`toggle-row ${on ? 'toggle-row-on' : ''}`}
                    onClick={() => execAction(`feature-toggle ${sq(item.key)}`, dispatch, true)}
                  >
                    <span>{item.label}</span>
                    <span className={`dot ${on ? 'dot-live' : ''}`} />
                  </button>
                );
              })}
            </div>
          </div>
        </div>
        <button className="dock-agy-btn" title="Estilo y funciones">⚙</button>
      </div>

      <button
        className="dock-agy-btn"
        title="Abrir Antigravity CLI (Alt+G)"
        onClick={() => execAction('open-agy')}
      >
        ✦
      </button>
      </div>
    </div>
  );
};
