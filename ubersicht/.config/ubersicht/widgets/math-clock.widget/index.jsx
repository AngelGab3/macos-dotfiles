import { React, css } from 'uebersicht';

const { useState, useEffect, useRef } = React;

export const refreshFrequency = 15000;
export const command =
  'PATH="/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:$HOME/.local/bin:$PATH" "$HOME/Scripts/bin/sequoia-fetch" ambient';

const DAEMON_URL = 'http://127.0.0.1:8767';

export const className = css`
  position: fixed;
  top: 0;
  left: 0;
  width: 100vw;
  height: 100vh;
  z-index: 0;
  display: flex;
  align-items: center;
  justify-content: center;
  background: #000000;
  pointer-events: none;
  user-select: none;
  -webkit-user-select: none;
  transition: background 900ms ease;

  .ambient-rain {
    position: fixed;
    inset: 0;
    width: 100vw;
    height: 100vh;
    pointer-events: none;
    overflow: hidden;
  }

  .rain-streak {
    animation: seqRainFall 2.4s linear infinite;
  }

  @keyframes seqRainFall {
    0% {
      transform: translate3d(0, -14vh, 0);
      opacity: 0;
    }
    15% {
      opacity: 1;
    }
    85% {
      opacity: 1;
    }
    100% {
      transform: translate3d(-4vw, 114vh, 0);
      opacity: 0;
    }
  }

  .math-clock-svg {
    position: relative;
    z-index: 1;
    width: min(64vh, 520px);
    height: min(64vh, 520px);
    transform: translateY(-22px);
    display: block;
    overflow: visible;
  }

  .focus-badge {
    position: fixed;
    bottom: 72px;
    left: 50%;
    transform: translateX(-50%);
    font-family: -apple-system, BlinkMacSystemFont, "SF Pro Text", system-ui, sans-serif;
    font-size: 9.5px;
    letter-spacing: 0.22em;
    text-transform: uppercase;
    opacity: 0.24;
    pointer-events: none;
  }
`;

const SERIF = "'STIXGeneral', 'Times New Roman', Georgia, serif";

const RAIN_DROPS = Array.from({ length: 18 }, (_, i) => ({
  x: (i * 5.9 + ((i * 17) % 7)) % 100,
  len: 26 + (i % 4) * 14,
  delay: -((i * 0.37) % 2.4),
  dur: 2.0 + (i % 5) * 0.28,
}));

function buildBackground(solarPhase, activeTheme, solarEnabled) {
  if (!solarEnabled) {
    if (activeTheme === 'everforest-slate') {
      return 'radial-gradient(circle at 50% 47%, #232a2e 0%, #14181a 78%)';
    }
    return 'radial-gradient(circle at 50% 47%, #09090b 0%, #000000 76%)';
  }

  const themeTint =
    activeTheme === 'everforest-slate'
      ? ['rgba(167, 192, 128, 0.08)', '#14181a']
      : activeTheme === 'nordic-chalk'
      ? ['rgba(92, 122, 116, 0.12)', '#0d1112']
      : ['rgba(255, 255, 255, 0.05)', '#000000'];

  switch (solarPhase) {
    case 'dawn':
      return 'radial-gradient(circle at 50% 62%, rgba(92, 120, 165, 0.16) 0%, rgba(18, 22, 34, 0.88) 46%, #020306 86%)';
    case 'day':
      return `radial-gradient(circle at 50% 44%, ${themeTint[0]} 0%, #0b0c10 56%, ${themeTint[1]} 88%)`;
    case 'golden':
      return 'radial-gradient(circle at 50% 56%, rgba(186, 122, 68, 0.15) 0%, rgba(28, 19, 14, 0.90) 48%, #040303 86%)';
    case 'dusk':
      return 'radial-gradient(circle at 50% 54%, rgba(96, 86, 148, 0.16) 0%, rgba(14, 12, 24, 0.92) 48%, #020204 86%)';
    default:
      return activeTheme === 'everforest-slate'
        ? 'radial-gradient(circle at 50% 47%, #1e2326 0%, #0d1012 78%)'
        : 'radial-gradient(circle at 50% 47%, #08090c 0%, #000000 76%)';
  }
}

const MathClock = ({ output }) => {
  const [now, setNow] = useState(() => new Date());

  let ambient = {};
  try {
    ambient = JSON.parse(output || '{}') || {};
  } catch (e) {
    ambient = {};
  }

  const features = ambient.features || {};
  const solarEnabled = features.solar_clock !== false;
  const audioEnabled = features.audio_clock !== false;
  const freeze = Boolean(ambient.freeze_animations);
  const focusActive = Boolean(ambient.focus_active);
  const solar = ambient.solar || { phase: 'night' };
  const weather = ambient.weather || {};
  const activeTheme = features.active_theme || 'sequoia-monochrome-light';
  const showRain = solarEnabled && Boolean(weather.is_rain) && !freeze;

  const bohrGroupRef = useRef(null);
  const e1Ref = useRef(null);
  const e2Ref = useRef(null);
  const e3Ref = useRef(null);
  const audioRef = useRef({
    playing: false,
    energy: 0,
    bass: 0,
    smoothEnergy: 0,
    smoothBass: 0,
    phase: 0,
  });
  const rafRef = useRef(null);

  useEffect(() => {
    const id = window.setInterval(() => setNow(new Date()), 1000);
    return () => window.clearInterval(id);
  }, []);

  // Optional SSE Bohr atom reactivity (stops completely when idle or frozen in Focus Mode)
  useEffect(() => {
    if (!audioEnabled || freeze) {
      if (bohrGroupRef.current) {
        bohrGroupRef.current.setAttribute('opacity', '0.14');
        bohrGroupRef.current.setAttribute('transform', 'translate(140 140) scale(1)');
      }
      if (rafRef.current !== null) {
        window.cancelAnimationFrame(rafRef.current);
        rafRef.current = null;
      }
      return;
    }

    let alive = true;
    let es = null;
    let retryTimer = null;
    let retryDelay = 4000;

    const step = () => {
      if (!alive) {
        rafRef.current = null;
        return;
      }
      const a = audioRef.current;
      const tgtE = a.playing ? a.energy : 0;
      const tgtB = a.playing ? a.bass : 0;
      a.smoothEnergy += (tgtE - a.smoothEnergy) * (tgtE > a.smoothEnergy ? 0.35 : 0.08);
      a.smoothBass += (tgtB - a.smoothBass) * (tgtB > a.smoothBass ? 0.40 : 0.08);
      a.phase += 0.012 + a.smoothEnergy * 0.045;

      const scale = 1 + a.smoothBass * 0.085;
      const op = Math.min(0.42, 0.14 + a.smoothEnergy * 0.24);
      if (bohrGroupRef.current) {
        bohrGroupRef.current.setAttribute(
          'transform',
          `translate(140 140) scale(${scale.toFixed(4)})`
        );
        bohrGroupRef.current.setAttribute('opacity', op.toFixed(3));
      }

      const placeElectron = (el, angleDeg, t) => {
        if (!el) return;
        const rad = (angleDeg * Math.PI) / 180;
        const ex = 50 * Math.cos(t);
        const ey = 19 * Math.sin(t);
        const rx = ex * Math.cos(rad) - ey * Math.sin(rad);
        const ry = ex * Math.sin(rad) + ey * Math.cos(rad);
        el.setAttribute('cx', rx.toFixed(2));
        el.setAttribute('cy', ry.toFixed(2));
      };

      placeElectron(e1Ref.current, 0, a.phase);
      placeElectron(e2Ref.current, 60, a.phase * 1.13 + 2.094);
      placeElectron(e3Ref.current, 120, a.phase * 0.91 + 4.188);

      if (!a.playing && a.smoothEnergy < 0.004 && a.smoothBass < 0.004) {
        if (bohrGroupRef.current) {
          bohrGroupRef.current.setAttribute('opacity', '0.14');
          bohrGroupRef.current.setAttribute('transform', 'translate(140 140) scale(1)');
        }
        rafRef.current = null;
        return;
      }
      rafRef.current = window.requestAnimationFrame(step);
    };

    const ensureLoop = () => {
      if (rafRef.current === null && alive) {
        rafRef.current = window.requestAnimationFrame(step);
      }
    };

    const connect = () => {
      if (!alive) return;
      try {
        es = new EventSource(`${DAEMON_URL}/api/events`);
      } catch (e) {
        scheduleRetry();
        return;
      }
      es.addEventListener('state', (ev) => {
        retryDelay = 4000;
        try {
          const d = JSON.parse(ev.data);
          audioRef.current.playing = d.status === 'playing';
          audioRef.current.energy = Number(d.energy) || 0;
          audioRef.current.bass = Number(d.bass) || 0;
          if (audioRef.current.playing) ensureLoop();
        } catch (err) {}
      });
      es.addEventListener('viz', (ev) => {
        try {
          const d = JSON.parse(ev.data);
          audioRef.current.playing = true;
          audioRef.current.energy = Number(d.e) || 0;
          audioRef.current.bass = Number(d.ba) || 0;
          ensureLoop();
        } catch (err) {}
      });
      es.onerror = () => {
        if (es) {
          es.close();
          es = null;
        }
        audioRef.current.playing = false;
        scheduleRetry();
      };
    };

    const scheduleRetry = () => {
      if (!alive || retryTimer) return;
      retryTimer = window.setTimeout(() => {
        retryTimer = null;
        retryDelay = Math.min(30000, Math.round(retryDelay * 1.7));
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
  }, [audioEnabled, freeze]);

  const h = now.getHours() % 12;
  const m = now.getMinutes();
  const s = now.getSeconds();

  const hourAngle = h * 30 + m * 0.5;
  const minAngle = m * 6 + s * 0.1;
  const secAngle = s * 6;

  const fg = activeTheme === 'everforest-slate' ? '#e6dcc2' : '#ffffff';
  const font = { fontFamily: SERIF, fill: fg };
  const bg = buildBackground(solar.phase, activeTheme, solarEnabled);

  return (
    <div
      style={{
        position: 'fixed',
        inset: 0,
        display: 'flex',
        alignItems: 'center',
        justifyContent: 'center',
        background: bg,
        transition: 'background 900ms ease',
      }}
    >
      {showRain && (
        <svg className="ambient-rain" viewBox="0 0 100 100" preserveAspectRatio="none">
          {RAIN_DROPS.map((d, i) => (
            <line
              key={i}
              className="rain-streak"
              x1={d.x}
              y1="0"
              x2={d.x - 0.9}
              y2={d.len * 0.16}
              stroke={fg}
              strokeOpacity="0.09"
              strokeWidth="0.16"
              strokeLinecap="round"
              style={{
                animationDuration: `${d.dur}s`,
                animationDelay: `${d.delay}s`,
              }}
            />
          ))}
        </svg>
      )}

      <svg
        className="math-clock-svg"
        viewBox="0 0 280 280"
        role="img"
        aria-label="Reloj analógico matemático"
      >
        {/* Subtle Bohr atom watermark in the center (audio-reactive when enabled) */}
        <g
          ref={bohrGroupRef}
          transform="translate(140 140)"
          opacity="0.14"
          stroke={fg}
          fill="none"
          strokeWidth="1.15"
        >
          <ellipse rx="50" ry="19" transform="rotate(0)" />
          <ellipse rx="50" ry="19" transform="rotate(60)" />
          <ellipse rx="50" ry="19" transform="rotate(120)" />
          <circle ref={e1Ref} cx="50" cy="0" r="3" fill={fg} stroke="none" />
          <circle ref={e2Ref} cx="-25" cy="-43.3" r="3" fill={fg} stroke="none" />
          <circle ref={e3Ref} cx="-25" cy="43.3" r="3" fill={fg} stroke="none" />
        </g>

        {/* 12: (30/5) / (19/38) */}
        <g transform="translate(140 28)" textAnchor="middle">
          <text x="0" y="-19.5" fontSize="8.8" {...font}>30</text>
          <line x1="-7" y1="-16" x2="7" y2="-16" stroke={fg} strokeWidth="0.7" />
          <text x="0" y="-6.5" fontSize="8.8" {...font}>5</text>
          <line x1="-10.5" y1="-2.5" x2="10.5" y2="-2.5" stroke={fg} strokeWidth="0.95" />
          <text x="0" y="8" fontSize="8.8" {...font}>19</text>
          <line x1="-7" y1="11" x2="7" y2="11" stroke={fg} strokeWidth="0.7" />
          <text x="0" y="20.5" fontSize="8.8" {...font}>38</text>
        </g>

        {/* 1: sin(π/2) */}
        <g transform="translate(196 46)">
          <text x="-15" y="3.5" fontSize="10.5" textAnchor="middle" {...font}>sin</text>
          <path d="M -4 -10.5 Q -8 0 -4 10.5" fill="none" stroke={fg} strokeWidth="0.8" />
          <text x="3.5" y="-2.5" fontSize="9.5" fontStyle="italic" textAnchor="middle" {...font}>π</text>
          <line x1="-2" y1="0.8" x2="9" y2="0.8" stroke={fg} strokeWidth="0.75" />
          <text x="3.5" y="10.5" fontSize="9" textAnchor="middle" {...font}>2</text>
          <path d="M 11 -10.5 Q 15 0 11 10.5" fill="none" stroke={fg} strokeWidth="0.8" />
        </g>

        {/* 2: (d/dx) 2x */}
        <g transform="translate(234 86)">
          <text x="-8" y="-3" fontSize="9.5" fontStyle="italic" textAnchor="middle" {...font}>d</text>
          <line x1="-15" y1="0" x2="-1" y2="0" stroke={fg} strokeWidth="0.8" />
          <text x="-8" y="9" fontSize="9.5" fontStyle="italic" textAnchor="middle" {...font}>dx</text>
          <text x="8" y="3.5" fontSize="10.5" textAnchor="middle" {...font}>
            2<tspan fontStyle="italic">x</tspan>
          </text>
        </g>

        {/* 3: det [5 1 ; 7 2] */}
        <g transform="translate(242 140)">
          <text x="-23" y="3.5" fontSize="10" textAnchor="middle" {...font}>det</text>
          <path d="M -9 -11 L -12 -11 L -12 11 L -9 11" fill="none" stroke={fg} strokeWidth="0.85" />
          <path d="M 13 -11 L 16 -11 L 16 11 L 13 11" fill="none" stroke={fg} strokeWidth="0.85" />
          <text x="-4" y="-1.5" fontSize="9.5" textAnchor="middle" {...font}>5</text>
          <text x="7.5" y="-1.5" fontSize="9.5" textAnchor="middle" {...font}>1</text>
          <text x="-4" y="8.8" fontSize="9.5" textAnchor="middle" {...font}>7</text>
          <text x="7.5" y="8.8" fontSize="9.5" textAnchor="middle" {...font}>2</text>
        </g>

        {/* 4: ∏_{n=1}^{3} (n+1)/n */}
        <g transform="translate(226 196)">
          <text x="-9" y="5" fontSize="18" textAnchor="middle" {...font}>∏</text>
          <text x="-9" y="-13" fontSize="6.8" textAnchor="middle" {...font}>3</text>
          <text x="-9" y="17" fontSize="6.8" textAnchor="middle" {...font}>
            <tspan fontStyle="italic">n</tspan>=1
          </text>
          <text x="14" y="-2.5" fontSize="8.8" textAnchor="middle" {...font}>
            <tspan fontStyle="italic">n</tspan>+1
          </text>
          <line x1="4.5" y1="0.8" x2="23.5" y2="0.8" stroke={fg} strokeWidth="0.75" />
          <text x="14" y="10" fontSize="8.8" fontStyle="italic" textAnchor="middle" {...font}>n</text>
        </g>

        {/* 5: √(√(7² + 24²)) */}
        <g transform="translate(192 238)">
          <path
            d="M -29 2 L -26 2 L -22.5 10 L -17 -11.5 L 28 -11.5"
            fill="none"
            stroke={fg}
            strokeWidth="0.85"
            strokeLinejoin="round"
          />
          <path
            d="M -19.5 3 L -17 3 L -14.5 8.5 L -10.5 -6.5 L 25 -6.5"
            fill="none"
            stroke={fg}
            strokeWidth="0.75"
            strokeLinejoin="round"
          />
          <text x="8" y="6.5" fontSize="9.2" textAnchor="middle" {...font}>
            7<tspan dy="-3" fontSize="6.3">2</tspan>
            <tspan dy="3"> + 24</tspan>
            <tspan dy="-3" fontSize="6.3">2</tspan>
          </text>
        </g>

        {/* 6: 3! */}
        <g transform="translate(140 258)" textAnchor="middle">
          <text x="0" y="4" fontSize="13.5" {...font}>3!</text>
        </g>

        {/* 7: (1/4) × C(8,2) */}
        <g transform="translate(88 238)">
          <text x="-17" y="-3.5" fontSize="8.8" textAnchor="middle" {...font}>1</text>
          <line x1="-22.5" y1="0.5" x2="-11.5" y2="0.5" stroke={fg} strokeWidth="0.75" />
          <text x="-17" y="10" fontSize="8.8" textAnchor="middle" {...font}>4</text>
          <text x="-6" y="3.5" fontSize="10" textAnchor="middle" {...font}>×</text>
          <path d="M 3 -10.5 Q -1 0 3 10.5" fill="none" stroke={fg} strokeWidth="0.8" />
          <text x="9.5" y="-1.5" fontSize="8.8" textAnchor="middle" {...font}>8</text>
          <text x="9.5" y="9" fontSize="8.8" textAnchor="middle" {...font}>2</text>
          <path d="M 16 -10.5 Q 20 0 16 10.5" fill="none" stroke={fg} strokeWidth="0.8" />
        </g>

        {/* 8: 2(2²) */}
        <g transform="translate(48 196)" textAnchor="middle">
          <text x="0" y="4" fontSize="11.5" {...font}>
            2(2<tspan dy="-4.5" fontSize="7.5">2</tspan>
            <tspan dy="4.5">)</tspan>
          </text>
        </g>

        {/* 9: ∫₀³ x² dx */}
        <g transform="translate(32 140)">
          <text x="-14" y="6" fontSize="22" textAnchor="middle" {...font}>∫</text>
          <text x="-6.5" y="-13.5" fontSize="7.2" textAnchor="middle" {...font}>3</text>
          <text x="-16" y="18" fontSize="7.2" textAnchor="middle" {...font}>0</text>
          <text x="11" y="3.5" fontSize="10.5" textAnchor="middle" {...font}>
            <tspan fontStyle="italic">x</tspan>
            <tspan dy="-4" fontSize="7">2</tspan>
            <tspan dy="4" fontStyle="italic"> dx</tspan>
          </text>
        </g>

        {/* 10: ∑_{n=1}^{4} n */}
        <g transform="translate(48 86)">
          <text x="-4" y="5" fontSize="18" textAnchor="middle" {...font}>∑</text>
          <text x="-4" y="-13" fontSize="6.8" textAnchor="middle" {...font}>4</text>
          <text x="-4" y="17" fontSize="6.8" textAnchor="middle" {...font}>
            <tspan fontStyle="italic">n</tspan>=1
          </text>
          <text x="11" y="3.5" fontSize="10.5" fontStyle="italic" textAnchor="middle" {...font}>n</text>
        </g>

        {/* 11: |⋃_{n=0}^{10} {n}| */}
        <g transform="translate(86 44)">
          <line x1="-21" y1="-14" x2="-21" y2="16" stroke={fg} strokeWidth="0.85" />
          <text x="-7" y="5" fontSize="16.5" textAnchor="middle" {...font}>⋃</text>
          <text x="-7" y="-12.5" fontSize="6.6" textAnchor="middle" {...font}>10</text>
          <text x="-7" y="16.5" fontSize="6.6" textAnchor="middle" {...font}>
            <tspan fontStyle="italic">n</tspan>=0
          </text>
          <text x="11" y="3.5" fontSize="9.5" textAnchor="middle" {...font}>
            {'{'}<tspan fontStyle="italic">n</tspan>{'}'}
          </text>
          <line x1="23" y1="-14" x2="23" y2="16" stroke={fg} strokeWidth="0.85" />
        </g>

        {/* Analog clock hands (fine white style) */}
        <g transform="translate(140 140)">
          <line
            x1="0"
            y1="12"
            x2="0"
            y2="-46"
            stroke={fg}
            strokeWidth="1.9"
            strokeLinecap="round"
            transform={`rotate(${hourAngle})`}
          />
          <line
            x1="0"
            y1="16"
            x2="0"
            y2="-72"
            stroke={fg}
            strokeWidth="1.25"
            strokeLinecap="round"
            transform={`rotate(${minAngle})`}
          />
          <line
            x1="0"
            y1="14"
            x2="0"
            y2="-76"
            stroke={fg}
            strokeOpacity="0.42"
            strokeWidth="0.75"
            strokeLinecap="round"
            transform={`rotate(${secAngle})`}
          />
          <circle cx="0" cy="0" r="2.2" fill={fg} />
        </g>
      </svg>

      {focusActive && (
        <div className="focus-badge" style={{ color: fg }}>
          focus
        </div>
      )}
    </div>
  );
};

export const render = ({ output }) => <MathClock output={output} />;
