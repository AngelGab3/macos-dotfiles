import { React, css } from 'uebersicht';

const { useState, useEffect } = React;

export const refreshFrequency = false;
export const command = undefined;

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
  background: radial-gradient(circle at 50% 47%, #09090b 0%, #000000 76%);
  pointer-events: none;
  user-select: none;
  -webkit-user-select: none;

  .math-clock-svg {
    width: min(64vh, 520px);
    height: min(64vh, 520px);
    transform: translateY(-22px);
    display: block;
    overflow: visible;
  }
`;

const SERIF = "'STIXGeneral', 'Times New Roman', Georgia, serif";

const MathClock = () => {
  const [now, setNow] = useState(() => new Date());

  useEffect(() => {
    const id = window.setInterval(() => setNow(new Date()), 1000);
    return () => window.clearInterval(id);
  }, []);

  const h = now.getHours() % 12;
  const m = now.getMinutes();
  const s = now.getSeconds();

  const hourAngle = h * 30 + m * 0.5;
  const minAngle = m * 6 + s * 0.1;
  const secAngle = s * 6;

  const fg = '#ffffff';
  const font = { fontFamily: SERIF, fill: fg };

  return (
    <svg
      className="math-clock-svg"
      viewBox="0 0 280 280"
      role="img"
      aria-label="Reloj analógico matemático"
    >
      {/* Subtle Bohr atom watermark in the center */}
      <g transform="translate(140 140)" opacity="0.14" stroke={fg} fill="none" strokeWidth="1.15">
        <ellipse rx="50" ry="19" transform="rotate(0)" />
        <ellipse rx="50" ry="19" transform="rotate(60)" />
        <ellipse rx="50" ry="19" transform="rotate(120)" />
        <circle cx="50" cy="0" r="3" fill={fg} stroke="none" />
        <circle cx="-25" cy="-43.3" r="3" fill={fg} stroke="none" />
        <circle cx="-25" cy="43.3" r="3" fill={fg} stroke="none" />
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
        {/* Hour hand */}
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
        {/* Minute hand */}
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
        {/* Second hand */}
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
  );
};

export const render = () => <MathClock />;
