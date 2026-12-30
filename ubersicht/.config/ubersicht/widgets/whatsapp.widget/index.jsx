import { React, css, run } from 'uebersicht';

const { useState, useRef, useEffect } = React;

export const refreshFrequency = 6000;

export const command =
  'PATH="/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:$HOME/.local/bin:$PATH" "$HOME/Scripts/bin/sequoia-fetch" whatsapp --limit 6 --messages 7';

const normName = (s) =>
  String(s || '')
    .normalize('NFKD')
    .replace(/[\u0300-\u036f]/g, '')
    .toLowerCase()
    .replace(/\s+/g, ' ')
    .trim();

export const updateState = (event, previousState) => {
  if (event.type === 'SEQUOIA/WA_DATA') {
    return { ...previousState, output: event.output, error: undefined };
  }
  if (event.type === 'SEQUOIA/WA_TOGGLE_FAV' && previousState && typeof previousState.output === 'string') {
    try {
      const parsed = JSON.parse(previousState.output);
      const target = normName(event.name);
      if (parsed && Array.isArray(parsed.chats) && target) {
        const chats = parsed.chats.map((c) =>
          normName(c.name) === target ? { ...c, is_favorite: !c.is_favorite } : c
        );
        const favs = Array.isArray(parsed.favorites) ? parsed.favorites.slice() : [];
        const existingIdx = favs.findIndex((f) => normName(f) === target);
        if (existingIdx >= 0) {
          favs.splice(existingIdx, 1);
        } else {
          favs.push(String(event.name || '').trim());
        }
        return {
          ...previousState,
          output: JSON.stringify({ ...parsed, chats, favorites: favs }),
          error: undefined,
        };
      }
    } catch (e) {
      // Ignore parse error and fall through
    }
    return previousState;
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
          dispatch({ type: 'SEQUOIA/WA_DATA', output: out });
        }
      })
      .catch(() => {});
  }
};

const sq = (s) => `'${String(s || '').replace(/'/g, "'\\''")}'`;

export const className = css`
  bottom: 14px;
  right: 14px;
  width: 248px;
  height: 248px;
  font-family: -apple-system, BlinkMacSystemFont, "SF Pro Text", "SF Pro Display", system-ui, sans-serif;
  font-size: 12px;
  line-height: 1.3;
  color: #f4f5f8;
  z-index: 8;
  user-select: none;
  pointer-events: none;
  overflow: visible;
  -webkit-font-smoothing: antialiased;
  box-sizing: border-box;

  * {
    box-sizing: border-box;
  }

  .arc-root {
    position: relative;
    width: 100%;
    height: 100%;
    overflow: visible;
    pointer-events: none;
  }

  /* Discreet Hub Orb seated in the upper-left focus of the Q4 ╯ arc */
  .hub-wrap {
    position: absolute;
    right: 124px;
    bottom: 124px;
    display: flex;
    align-items: center;
    gap: 6px;
    pointer-events: auto;
    z-index: 20;
  }

  .hub-refresh {
    width: 22px;
    height: 22px;
    border-radius: 50%;
    border: 1px solid rgba(255, 255, 255, 0.16);
    background: rgba(14, 15, 20, 0.58);
    backdrop-filter: blur(24px) saturate(170%);
    -webkit-backdrop-filter: blur(24px) saturate(170%);
    color: rgba(244, 245, 248, 0.88);
    font-size: 11px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    cursor: pointer;
    opacity: 0;
    transform: translateX(6px) scale(0.92);
    transition: opacity 190ms ease, transform 220ms cubic-bezier(0.34, 1.56, 0.64, 1), background 140ms ease;
    padding: 0;
  }

  .hub-wrap:hover .hub-refresh {
    opacity: 0.9;
    transform: translateX(0) scale(1);
  }

  .hub-refresh:hover {
    opacity: 1 !important;
    background: rgba(255, 255, 255, 0.18);
  }

  .hub-orb {
    position: relative;
    width: 38px;
    height: 38px;
    border-radius: 50%;
    border: 1px solid rgba(255, 255, 255, 0.22);
    background-color: rgba(14, 15, 20, 0.56);
    background-image: linear-gradient(
      140deg,
      rgba(255, 255, 255, 0.16) 0%,
      rgba(255, 255, 255, 0.02) 52%,
      rgba(52, 211, 153, 0.08) 100%
    );
    backdrop-filter: blur(28px) saturate(185%);
    -webkit-backdrop-filter: blur(28px) saturate(185%);
    box-shadow:
      0 10px 26px rgba(0, 0, 0, 0.50),
      inset 0 1px 0 rgba(255, 255, 255, 0.30),
      inset 0 -1px 0 rgba(255, 255, 255, 0.06);
    color: #f4f5f8;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    cursor: pointer;
    transition: transform 240ms cubic-bezier(0.34, 1.56, 0.64, 1), border-color 180ms ease, box-shadow 220ms ease;
    padding: 0;
  }

  .hub-orb.has-unread {
    border-color: rgba(52, 211, 153, 0.56);
    box-shadow:
      0 10px 28px rgba(0, 0, 0, 0.54),
      0 0 18px rgba(52, 211, 153, 0.22),
      inset 0 1px 0 rgba(255, 255, 255, 0.32);
  }

  .hub-orb:hover {
    transform: scale(1.10);
    border-color: rgba(255, 255, 255, 0.42);
  }

  .hub-orb.has-unread:hover {
    border-color: rgba(52, 211, 153, 0.85);
  }

  .wa-icon {
    width: 17px;
    height: 17px;
    opacity: 0.90;
  }

  .hub-badge {
    position: absolute;
    top: -4px;
    right: -4px;
    min-width: 16px;
    height: 16px;
    padding: 0 4px;
    border-radius: 999px;
    background: #34d399;
    color: #071510;
    font-size: 9px;
    font-weight: 800;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    line-height: 1;
    box-shadow: 0 2px 8px rgba(0, 0, 0, 0.52), 0 0 10px rgba(52, 211, 153, 0.42);
  }

  /* Floating Avatar Nodes along the 4th-Quadrant ╯ Arc */
  .arc-node {
    position: absolute;
    width: 46px;
    height: 46px;
    pointer-events: auto;
    cursor: pointer;
    z-index: 12;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    transition: transform 240ms cubic-bezier(0.34, 1.56, 0.64, 1), z-index 0ms;
  }

  .arc-node:hover,
  .arc-node.is-active {
    transform: scale(1.18);
    z-index: 25;
  }

  .avatar-wrap {
    position: relative;
    width: 42px;
    height: 42px;
    flex-shrink: 0;
  }

  .avatar-img {
    width: 42px;
    height: 42px;
    border-radius: 50%;
    object-fit: cover;
    display: block;
    border: 1.5px solid rgba(255, 255, 255, 0.24);
    background: rgba(16, 18, 24, 0.78);
    box-shadow:
      0 8px 22px rgba(0, 0, 0, 0.48),
      0 0 0 1px rgba(255, 255, 255, 0.06);
    transition: border-color 180ms ease, box-shadow 200ms ease;
  }

  .avatar-fallback {
    width: 42px;
    height: 42px;
    border-radius: 50%;
    background: rgba(18, 20, 28, 0.78);
    backdrop-filter: blur(20px) saturate(170%);
    -webkit-backdrop-filter: blur(20px) saturate(170%);
    border: 1.5px solid rgba(255, 255, 255, 0.24);
    box-shadow:
      0 8px 22px rgba(0, 0, 0, 0.48),
      inset 0 1px 0 rgba(255, 255, 255, 0.24);
    color: #f4f5f8;
    font-size: 12.5px;
    font-weight: 700;
    display: flex;
    align-items: center;
    justify-content: center;
    letter-spacing: 0.03em;
    transition: border-color 180ms ease, box-shadow 200ms ease;
  }

  .arc-node.is-unread .avatar-img,
  .arc-node.is-unread .avatar-fallback {
    border-color: rgba(52, 211, 153, 0.78);
    box-shadow:
      0 8px 24px rgba(0, 0, 0, 0.56),
      0 0 14px rgba(52, 211, 153, 0.26);
  }

  .arc-node.is-fav .avatar-img,
  .arc-node.is-fav .avatar-fallback {
    border-color: rgba(251, 191, 36, 0.70);
    box-shadow:
      0 8px 22px rgba(0, 0, 0, 0.52),
      0 0 14px rgba(251, 191, 36, 0.22);
  }

  .arc-node:hover .avatar-img,
  .arc-node.is-active .avatar-img,
  .arc-node:hover .avatar-fallback,
  .arc-node.is-active .avatar-fallback {
    border-color: rgba(255, 255, 255, 0.88);
  }

  .arc-node.is-unread:hover .avatar-img,
  .arc-node.is-unread.is-active .avatar-img,
  .arc-node.is-unread:hover .avatar-fallback,
  .arc-node.is-unread.is-active .avatar-fallback {
    border-color: #34d399;
  }

  .arc-node.is-fav:hover .avatar-img,
  .arc-node.is-fav.is-active .avatar-img,
  .arc-node.is-fav:hover .avatar-fallback,
  .arc-node.is-fav.is-active .avatar-fallback {
    border-color: #fbbf24;
  }

  .fav-dot {
    position: absolute;
    top: -3px;
    left: -3px;
    font-size: 10px;
    line-height: 1;
    color: #fbbf24;
    text-shadow: 0 0 8px rgba(251, 191, 36, 0.85), 0 1px 3px rgba(0, 0, 0, 0.78);
    pointer-events: none;
  }

  .badge {
    position: absolute;
    top: -3px;
    right: -4px;
    min-width: 16px;
    height: 16px;
    padding: 0 4px;
    border-radius: 999px;
    background: #34d399;
    color: #071510;
    font-size: 9px;
    font-weight: 800;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    line-height: 1;
    box-shadow: 0 2px 6px rgba(0, 0, 0, 0.55), 0 0 8px rgba(52, 211, 153, 0.35);
  }

  /* Name pill positioned slightly above-left so bottom-edge avatars never clip */
  .name-pill {
    position: absolute;
    bottom: calc(100% + 4px);
    left: 50%;
    transform: translateX(-56%) translateY(4px);
    max-width: 84px;
    padding: 2.5px 7px;
    border-radius: 999px;
    background: rgba(12, 14, 20, 0.76);
    backdrop-filter: blur(18px) saturate(180%);
    -webkit-backdrop-filter: blur(18px) saturate(180%);
    border: 1px solid rgba(255, 255, 255, 0.16);
    color: #f4f5f8;
    font-size: 9.2px;
    font-weight: 550;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    box-shadow: 0 6px 14px rgba(0, 0, 0, 0.42);
    pointer-events: none;
    opacity: 0;
    transition: opacity 150ms ease, transform 200ms cubic-bezier(0.34, 1.56, 0.64, 1);
  }

  .arc-node:hover .name-pill,
  .arc-node.is-active .name-pill {
    opacity: 1;
    transform: translateX(-56%) translateY(0);
  }

  .arc-node.is-unread .name-pill {
    font-weight: 650;
    border-color: rgba(52, 211, 153, 0.38);
  }

  /* macOS / iMessage-style Liquid Glass Chat Popover */
  .popover-wrap {
    position: absolute;
    width: 308px;
    padding-right: 16px;
    pointer-events: auto;
    z-index: 40;
    transition: right 220ms cubic-bezier(0.22, 1, 0.36, 1), bottom 220ms cubic-bezier(0.22, 1, 0.36, 1);
  }

  @keyframes waPopIn {
    from {
      opacity: 0;
      transform: translateX(10px) scale(0.94);
    }
    to {
      opacity: 1;
      transform: translateX(0) scale(1);
    }
  }

  .chat-popover {
    position: relative;
    overflow: visible;
    border-radius: 18px;
    background-color: rgba(12, 14, 20, 0.82);
    backdrop-filter: blur(44px) saturate(200%) brightness(1.06);
    -webkit-backdrop-filter: blur(44px) saturate(200%) brightness(1.06);
    border: 1px solid rgba(255, 255, 255, 0.20);
    box-shadow:
      0 24px 58px rgba(0, 0, 0, 0.66),
      inset 0 1px 0 rgba(255, 255, 255, 0.30),
      inset 0 -1px 0 rgba(255, 255, 255, 0.06);
    background-image: linear-gradient(
      145deg,
      rgba(255, 255, 255, 0.11) 0%,
      rgba(255, 255, 255, 0.015) 48%,
      rgba(52, 211, 153, 0.04) 100%
    );
    animation: waPopIn 200ms cubic-bezier(0.34, 1.4, 0.64, 1);
  }

  .pop-inner {
    border-radius: 18px;
    overflow: hidden;
  }

  .pop-caret {
    position: absolute;
    right: -6px;
    width: 10px;
    height: 10px;
    transform: rotate(45deg);
    background: rgba(12, 14, 20, 0.86);
    border-top: 1px solid rgba(255, 255, 255, 0.20);
    border-right: 1px solid rgba(255, 255, 255, 0.20);
    pointer-events: none;
    transition: bottom 220ms cubic-bezier(0.22, 1, 0.36, 1);
  }

  .pop-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 11px 12px;
    border-bottom: 1px solid rgba(255, 255, 255, 0.08);
  }

  .pop-head-left {
    display: flex;
    align-items: center;
    gap: 9px;
    min-width: 0;
    flex: 1;
  }

  .pop-avatar-img {
    width: 30px;
    height: 30px;
    border-radius: 50%;
    object-fit: cover;
    border: 1.25px solid rgba(255, 255, 255, 0.24);
    flex-shrink: 0;
  }

  .pop-avatar-img.is-unread,
  .pop-avatar-fallback.is-unread {
    border-color: rgba(52, 211, 153, 0.78);
  }

  .pop-avatar-img.is-fav,
  .pop-avatar-fallback.is-fav {
    border-color: rgba(251, 191, 36, 0.72);
  }

  .pop-avatar-fallback {
    width: 30px;
    height: 30px;
    border-radius: 50%;
    background: rgba(255, 255, 255, 0.14);
    border: 1.25px solid rgba(255, 255, 255, 0.24);
    font-size: 10.5px;
    font-weight: 700;
    display: flex;
    align-items: center;
    justify-content: center;
    flex-shrink: 0;
  }

  .pop-meta {
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 1px;
  }

  .pop-name {
    font-size: 12.5px;
    font-weight: 650;
    letter-spacing: -0.01em;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .pop-sub {
    display: flex;
    align-items: center;
    gap: 4px;
    font-size: 9.8px;
    opacity: 0.60;
  }

  .pop-status-dot {
    width: 5px;
    height: 5px;
    border-radius: 999px;
    flex-shrink: 0;
    background: #34d399;
  }

  .pop-status-dot.is-fav {
    background: #fbbf24;
  }

  .pop-actions {
    display: flex;
    align-items: center;
    gap: 5px;
    flex-shrink: 0;
  }

  .star-btn {
    background: rgba(255, 255, 255, 0.06);
    border: 1px solid rgba(255, 255, 255, 0.14);
    border-radius: 999px;
    color: #f4f5f8;
    font-size: 13px;
    line-height: 1;
    width: 26px;
    height: 26px;
    padding: 0;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    cursor: pointer;
    opacity: 0.78;
    transition: opacity 130ms ease, transform 180ms cubic-bezier(0.34, 1.56, 0.64, 1), background 130ms ease, border-color 130ms ease, color 130ms ease;
  }

  .star-btn:hover {
    opacity: 1;
    background: rgba(255, 255, 255, 0.14);
    transform: scale(1.08);
  }

  .star-btn.is-fav {
    color: #fbbf24;
    border-color: rgba(251, 191, 36, 0.45);
    background: rgba(251, 191, 36, 0.14);
    text-shadow: 0 0 8px rgba(251, 191, 36, 0.55);
    opacity: 1;
  }

  .open-btn {
    background: rgba(255, 255, 255, 0.10);
    border: 1px solid rgba(255, 255, 255, 0.16);
    border-radius: 999px;
    color: #f4f5f8;
    font-family: inherit;
    font-size: 10.5px;
    font-weight: 550;
    height: 26px;
    padding: 0 10px;
    cursor: pointer;
    transition: background 140ms ease, border-color 140ms ease;
  }

  .open-btn:hover {
    background: rgba(52, 211, 153, 0.22);
    border-color: rgba(52, 211, 153, 0.44);
  }

  .pop-body {
    max-height: 256px;
    overflow-y: auto;
    padding: 11px 11px 12px 11px;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .pop-body::-webkit-scrollbar {
    width: 4px;
  }

  .pop-body::-webkit-scrollbar-track {
    background: transparent;
  }

  .pop-body::-webkit-scrollbar-thumb {
    background: rgba(255, 255, 255, 0.18);
    border-radius: 999px;
  }

  .bubble-row {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
  }

  .bubble-row.from-me {
    align-items: flex-end;
  }

  .bubble {
    max-width: 86%;
    border-radius: 14px 14px 14px 4px;
    padding: 7px 10px 5.5px 10px;
    background: rgba(255, 255, 255, 0.09);
    border: 1px solid rgba(255, 255, 255, 0.09);
    font-size: 11.4px;
    line-height: 1.38;
    word-break: break-word;
  }

  .bubble-row.from-me .bubble {
    border-radius: 14px 14px 4px 14px;
    background: rgba(52, 211, 153, 0.18);
    border-color: rgba(52, 211, 153, 0.30);
  }

  .bubble-sender {
    font-size: 9.5px;
    font-weight: 600;
    color: rgba(52, 211, 153, 0.88);
    margin-bottom: 2px;
  }

  .bubble-time {
    font-size: 8.5px;
    opacity: 0.48;
    text-align: right;
    margin-top: 2px;
    font-variant-numeric: tabular-nums;
  }

  /* Compact corner fallback card for errors / permissions / empty */
  .fallback-card {
    position: absolute;
    bottom: 8px;
    right: 8px;
    width: 240px;
    border-radius: 16px;
    padding: 12px 13px;
    pointer-events: auto;
    background-color: rgba(14, 15, 20, 0.68);
    backdrop-filter: blur(34px) saturate(180%);
    -webkit-backdrop-filter: blur(34px) saturate(180%);
    border: 1px solid rgba(255, 255, 255, 0.20);
    box-shadow: 0 16px 40px rgba(0, 0, 0, 0.50);
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .state-title {
    font-size: 11.5px;
    font-weight: 600;
  }

  .muted {
    font-size: 10.5px;
    opacity: 0.65;
    line-height: 1.35;
  }

  .retry-btn {
    align-self: flex-start;
    margin-top: 2px;
    background: rgba(255, 255, 255, 0.12);
    border: 1px solid rgba(255, 255, 255, 0.22);
    border-radius: 7px;
    color: #f4f5f8;
    font-family: inherit;
    font-size: 10.5px;
    font-weight: 500;
    padding: 4px 9px;
    cursor: pointer;
    transition: background 130ms ease;
  }

  .retry-btn:hover {
    background: rgba(255, 255, 255, 0.22);
  }
`;

const WhatsAppIcon = () => (
  <svg
    className="wa-icon"
    viewBox="0 0 24 24"
    fill="none"
    stroke="currentColor"
    strokeWidth="1.8"
    strokeLinecap="round"
    strokeLinejoin="round"
  >
    <path d="M21 11.5a8.38 8.38 0 0 1-.9 3.8 8.5 8.5 0 0 1-7.6 4.7 8.38 8.38 0 0 1-3.8-.9L3 21l1.9-5.7a8.38 8.38 0 0 1-.9-3.8 8.5 8.5 0 0 1 4.7-7.6 8.38 8.38 0 0 1 3.8-.9h.5a8.48 8.48 0 0 1 8 8v.5Z" />
  </svg>
);

const ChatAvatar = ({ chat, size = 'arc' }) => {
  const isPop = size === 'pop';
  const statusCls = isPop
    ? `${Number(chat.unread || 0) > 0 ? ' is-unread' : ''}${chat.is_favorite ? ' is-fav' : ''}`
    : '';
  if (chat.avatar) {
    return (
      <img
        className={(isPop ? 'pop-avatar-img' : 'avatar-img') + statusCls}
        src={chat.avatar}
        alt=""
        draggable={false}
      />
    );
  }
  return (
    <div className={(isPop ? 'pop-avatar-fallback' : 'avatar-fallback') + statusCls}>
      {chat.initials || '?'}
    </div>
  );
};

const WhatsAppWidget = ({ output, error, dispatch }) => {
  const [hoveredKey, setHoveredKey] = useState(null);
  const closeTimerRef = useRef(null);
  const bodyRef = useRef(null);

  const cancelClose = () => {
    if (closeTimerRef.current) {
      clearTimeout(closeTimerRef.current);
      closeTimerRef.current = null;
    }
  };

  const scheduleClose = () => {
    cancelClose();
    closeTimerRef.current = setTimeout(() => {
      setHoveredKey(null);
      closeTimerRef.current = null;
    }, 360);
  };

  useEffect(() => {
    return () => cancelClose();
  }, []);

  useEffect(() => {
    if (hoveredKey && bodyRef.current) {
      bodyRef.current.scrollTop = bodyRef.current.scrollHeight;
    }
  }, [hoveredKey]);

  const fallbackCard = (title, body, btnLabel, onBtn) => (
    <div className="arc-root">
      <div className="fallback-card">
        <div className="state-title">{title}</div>
        <div className="muted">{body}</div>
        {btnLabel ? (
          <button className="retry-btn" onClick={onBtn}>
            {btnLabel}
          </button>
        ) : null}
      </div>
    </div>
  );

  if (error) {
    return fallbackCard('WhatsApp', String(error).slice(0, 90), 'Reintentar', () =>
      execAction('wa-refresh', dispatch, true)
    );
  }

  let data = null;
  try {
    data = JSON.parse(output || '{}');
  } catch (e) {
    return fallbackCard('WhatsApp', 'Cargando chats…');
  }

  const status = data.status || 'ok';
  const unreadTotal = Number(data.unread_total || 0);
  const chats = Array.isArray(data.chats) ? data.chats : [];

  if (status === 'permission_denied') {
    return fallbackCard(
      'Acceso requerido',
      'Activa Acceso total al disco para Übersicht en Configuración.',
      'Reintentar',
      () => execAction('wa-refresh', dispatch, true)
    );
  }

  if (status === 'not_signed_in') {
    return fallbackCard(
      'WhatsApp',
      'Abre WhatsApp e inicia sesión.',
      'Abrir WhatsApp',
      () => execAction("wa-open-chat ''")
    );
  }

  if (status === 'error') {
    return fallbackCard(
      'WhatsApp',
      data.message || 'Error al leer WhatsApp.',
      'Reintentar',
      () => execAction('wa-refresh', dispatch, true)
    );
  }

  if (chats.length === 0) {
    return fallbackCard('WhatsApp', 'Sin chats recientes.');
  }

  const visibleChats = chats.slice(0, 6);
  const count = visibleChats.length;
  // 4th-quadrant ╯ arc hugging the bottom-right corner
  const cornerPad = 24;
  const radius = count <= 4 ? 156 : 176;
  const startDeg = 4;
  const endDeg = 86;

  const nodes = visibleChats.map((chat, idx) => {
    const key = chat.jid || String(chat.pk || idx);
    const angleDeg = count === 1 ? 45 : startDeg + (idx * (endDeg - startDeg)) / (count - 1);
    const rad = (angleDeg * Math.PI) / 180;
    const cx = cornerPad + radius * (1 - Math.cos(rad));
    const cy = cornerPad + radius * (1 - Math.sin(rad));
    return { chat, key, cx, cy };
  });

  const activeNode = hoveredKey
    ? nodes.find((n) => n.key === hoveredKey) || null
    : null;
  const activeChat = activeNode ? activeNode.chat : null;

  const popRight = activeNode ? Math.max(216, Math.round(activeNode.cx + 34)) : 0;
  const popBottom = activeNode ? Math.round(Math.max(10, Math.min(180, activeNode.cy - 44))) : 0;
  const caretBottom = activeNode
    ? Math.round(Math.max(18, Math.min(210, activeNode.cy - popBottom)))
    : 24;

  const activeMsgs = activeChat
    ? (Array.isArray(activeChat.messages) && activeChat.messages.length > 0
        ? activeChat.messages
        : activeChat.preview
          ? [{ text: activeChat.preview, from_me: Boolean(activeChat.from_me), sender: '', time: activeChat.time_label || '' }]
          : [])
    : [];

  return (
    <div className={`arc-root${activeChat ? ' has-hover' : ''}`}>
      {/* Full conversation popover anchored cleanly to the left of the arc */}
      {activeChat ? (
        <div
          className="popover-wrap"
          style={{ right: `${popRight}px`, bottom: `${popBottom}px` }}
          onMouseEnter={cancelClose}
          onMouseLeave={scheduleClose}
        >
          <div className="chat-popover" key={activeNode.key}>
            <span className="pop-caret" style={{ bottom: `${caretBottom - 5}px` }} />
            <div className="pop-inner">
              <div className="pop-header">
                <div className="pop-head-left">
                  <ChatAvatar chat={activeChat} size="pop" />
                  <div className="pop-meta">
                    <div className="pop-name">{activeChat.name}</div>
                    <div className="pop-sub">
                      {activeChat.is_favorite ? (
                        <span className="pop-status-dot is-fav" />
                      ) : Number(activeChat.unread || 0) > 0 ? (
                        <span className="pop-status-dot" />
                      ) : null}
                      <span>
                        {activeChat.time_label || ''}
                        {activeChat.is_favorite ? ' · Favorito de Ada' : activeChat.is_pinned ? ' · Fijado' : ''}
                      </span>
                    </div>
                  </div>
                </div>
                <div className="pop-actions">
                  <button
                    className={`star-btn${activeChat.is_favorite ? ' is-fav' : ''}`}
                    title={activeChat.is_favorite ? 'Quitar de avisos de Ada' : 'Avisar con Ada cuando escriba'}
                    onMouseDown={(e) => e.stopPropagation()}
                    onClick={(e) => {
                      e.stopPropagation();
                      const chatName = activeChat.name || '';
                      if (typeof dispatch === 'function') {
                        dispatch({ type: 'SEQUOIA/WA_TOGGLE_FAV', name: chatName });
                      }
                      execAction(`wa-fav-toggle ${sq(chatName)}`, dispatch, true);
                    }}
                  >
                    {activeChat.is_favorite ? '★' : '☆'}
                  </button>
                  <button
                    className="open-btn"
                    title="Abrir chat en WhatsApp"
                    onClick={(e) => {
                      e.stopPropagation();
                      execAction(`wa-open-chat ${sq(activeChat.jid || '')}`);
                    }}
                  >
                    Abrir ↗
                  </button>
                </div>
              </div>
              <div className="pop-body" ref={bodyRef}>
                {activeMsgs.map((m, mi) => (
                  <div key={mi} className={`bubble-row${m.from_me ? ' from-me' : ''}`}>
                    <div className="bubble">
                      {m.sender ? <div className="bubble-sender">{m.sender}</div> : null}
                      <div>{m.text}</div>
                      {m.time ? <div className="bubble-time">{m.time}</div> : null}
                    </div>
                  </div>
                ))}
              </div>
            </div>
          </div>
        </div>
      ) : null}

      {/* Floating avatars arranged along the 4th-quadrant ╯ arc */}
      {nodes.map(({ chat, key, cx, cy }) => {
        const unread = Number(chat.unread || 0);
        const isFav = Boolean(chat.is_favorite);
        const isActive = hoveredKey === key;

        return (
          <div
            key={key}
            className={`arc-node${unread > 0 ? ' is-unread' : ''}${isFav ? ' is-fav' : ''}${isActive ? ' is-active' : ''}`}
            style={{ right: `${cx - 23}px`, bottom: `${cy - 23}px` }}
            onMouseEnter={() => {
              cancelClose();
              setHoveredKey(key);
            }}
            onMouseLeave={scheduleClose}
            onClick={() => execAction(`wa-open-chat ${sq(chat.jid || '')}`)}
          >
            <div className="avatar-wrap">
              <ChatAvatar chat={chat} size="arc" />
              {isFav ? <span className="fav-dot">★</span> : null}
              {unread > 0 ? <span className="badge">{unread > 99 ? '99+' : unread}</span> : null}
            </div>
            <span className="name-pill">{chat.name}</span>
          </div>
        );
      })}

      {/* Discreet Hub Orb seated inside the concave focus of the ╯ arc */}
      <div className="hub-wrap">
        <button
          className="hub-refresh"
          title="Actualizar chats"
          onClick={() => execAction('wa-refresh', dispatch, true)}
        >
          ↻
        </button>
        <button
          className={`hub-orb${unreadTotal > 0 ? ' has-unread' : ''}`}
          title="Abrir WhatsApp"
          onClick={() => execAction("wa-open-chat ''")}
        >
          <WhatsAppIcon />
          {unreadTotal > 0 ? <span className="hub-badge">{unreadTotal > 99 ? '99+' : unreadTotal}</span> : null}
        </button>
      </div>
    </div>
  );
};

export const render = (props, dispatchArg) => {
  const { output, error } = props || {};
  const dispatch = (props && props.dispatch) || dispatchArg;
  return <WhatsAppWidget output={output} error={error} dispatch={dispatch} />;
};
