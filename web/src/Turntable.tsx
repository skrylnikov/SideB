import { useStore } from "@nanostores/react";
import {
  useLayoutEffect,
  useRef,
  useState,
  type ReactNode,
  type CSSProperties,
  type PointerEvent,
} from "react";
import { position, seek } from "./player";
import { rotation, scratching, prepareScratch } from "./stylus";

function Pickup({
  duration,
  playing,
  track,
}: {
  duration: number;
  playing: boolean;
  track?: string;
}) {
  const at = useStore(position),
    cue = useStore(scratching);
  const progress = duration ? Math.min(1, Math.max(0, at / duration)) : 0;
  // The spindle is (617, 500) in this viewBox. The pivot at (53, 380)
  // clears the 500-unit disc. The stylus travels from radius 439 to 231.
  const arm = useRef<SVGGElement>(null);
  const previous = useRef(track);
  useLayoutEffect(() => {
    if (
      previous.current !== track &&
      !matchMedia("(prefers-reduced-motion: reduce)").matches
    ) {
      arm.current?.animate(
        [
          { transform: "translateY(0)" },
          { transform: "translateY(-8px)", offset: 0.35 },
          { transform: "translateY(0)" },
        ],
        { duration: 480 },
      );
    }
    previous.current = track;
  }, [track]);
  return (
    <svg
      className="pickup"
      data-cue={cue}
      viewBox="117 0 1000 1000"
      aria-hidden="true"
    >
      <defs>
        <linearGradient id="chrome">
          <stop stopColor="#2c3036" />
          <stop offset=".18" stopColor="#989795" />
          <stop offset=".42" stopColor="#fffef5" />
          <stop offset=".6" stopColor="#c7c7c5" />
          <stop offset="1" stopColor="#3c3b39" />
        </linearGradient>
        <radialGradient id="knob" cx=".35" cy=".2" r=".85">
          <stop stopColor="#646360" />
          <stop offset=".55" stopColor="#292929" />
          <stop offset="1" stopColor="#111" />
        </radialGradient>
      </defs>
      <circle cx="53" cy="380" r="52" fill="#121315" />
      <circle cx="53" cy="380" r="47" fill="url(#chrome)" />
      <circle cx="53" cy="380" r="42" fill="#232221" />
      <g
        className="bearing"
        style={{
          transform:
            "rotate(" + (playing || cue ? -22 - progress * 39 : 4) + "deg)",
        }}
      >
        <g ref={arm} className="lever">
          <rect
            x="41"
            y="312"
            width="24"
            height="330"
            rx="8"
            fill="url(#chrome)"
            stroke="#242222"
            strokeWidth="2"
          />
          <rect
            x="23"
            y="307"
            width="60"
            height="38"
            rx="8"
            fill="url(#chrome)"
            stroke="#282729"
            strokeWidth="3"
          />
          <path d="M25 315H81M25 337H81" stroke="#191818" strokeWidth="6" />
          <path
            d="M53 620V636 Q53 651 62 665L76 688"
            fill="none"
            stroke="#232324"
            strokeWidth="25"
          />
          <path
            d="M53 620V636 Q53 651 62 665L76 688"
            fill="none"
            stroke="url(#chrome)"
            strokeWidth="21"
          />
          <rect x="38" y="438" width="30" height="18" rx="3" fill="#242424" />
          <g transform="translate(73 673) rotate(-17)">
            <rect
              x="-24"
              y="18"
              width="48"
              height="51"
              rx="4"
              fill="#ed5529"
              stroke="#161515"
              strokeWidth="4"
            />
            <path
              d="M-21 -10H21L28 50H-28Z"
              fill="#1e1f21"
              stroke="#101113"
              strokeWidth="3"
            />
            <rect x="-13" width="26" height="34" rx="3" fill="url(#chrome)" />
            <path
              d="M20 14L52 4H67"
              fill="none"
              stroke="#ccc"
              strokeWidth="8"
              strokeLinecap="round"
            />
            <circle cy="17" r="6" fill="#333" />
          </g>
        </g>
      </g>
      <circle
        cx="53"
        cy="380"
        r="32"
        fill="url(#knob)"
        stroke="#141414"
        strokeWidth="3"
      />
      <circle cx="53" cy="380" r="14" fill="url(#chrome)" />
      <path d="M46 387L60 373" stroke="#353433" strokeWidth="4" />
    </svg>
  );
}

type Props = {
  album: string;
  track?: string;
  duration: number;
  playing: boolean;
  kind: string;
  paint: CSSProperties;
  children: ReactNode;
};
export function Vinyl({
  kind,
  playing,
  paint,
  angle = 0,
  children,
}: Pick<Props, "playing" | "children"> & {
  kind?: string;
  paint?: CSSProperties;
  angle?: number;
}) {
  return (
    <div className="disc" data-kind={kind} data-playing={playing} style={paint}>
      <div className="press" style={{ rotate: angle + "deg" }}>
        <div className="pattern" />
        <div className="sticker">{children}</div>
      </div>
    </div>
  );
}

export function Turntable({
  album,
  track,
  duration,
  playing,
  kind,
  paint,
  children,
}: Props) {
  const angle = useStore(rotation),
    cue = useStore(scratching);
  const drag = useRef<
    { id: number; x: number; at: number; track: string } | undefined
  >(undefined);
  const last = useRef<{ album: string; record: ReactNode } | undefined>(
    undefined,
  );
  const [out, setOut] = useState<ReactNode>();
  const record = (
    <Vinyl kind={kind} playing={playing} paint={paint} angle={angle}>
      {children}
    </Vinyl>
  );
  useLayoutEffect(() => {
    const prev = last.current;
    last.current = { album, record };
    if (
      prev &&
      prev.album !== album &&
      !matchMedia("(prefers-reduced-motion: reduce)").matches
    )
      setOut(prev.record);
  });
  useLayoutEffect(() => {
    if (!out) return;
    const timer = setTimeout(() => setOut(undefined), 850);
    return () => clearTimeout(timer);
  }, [out]);
  function down(e: PointerEvent<HTMLDivElement>) {
    if (!track || !duration || e.button !== 0 || !e.isPrimary) return;
    prepareScratch();
    e.currentTarget.setPointerCapture(e.pointerId);
    drag.current = { id: e.pointerId, x: e.clientX, at: position.get(), track };
  }
  function move(e: PointerEvent<HTMLDivElement>) {
    const start = drag.current;
    if (!start || start.id !== e.pointerId || track !== start.track) return;
    const span = e.currentTarget.clientWidth * 0.55;
    const time = start.at + ((e.clientX - start.x) * duration) / span;
    seek(Math.max(0, Math.min(duration - 0.05, time)));
  }
  return (
    <div
      className="deck"
      data-cue={cue}
      data-loaded={!!track}
      onPointerDown={down}
      onPointerMove={move}
      onLostPointerCapture={() => (drag.current = undefined)}
      title={
        track ? "Потяните пластинку влево или вправо для перемотки" : undefined
      }
    >
      <div className="changer" key={album} data-swap={!!out}>
        {out && (
          <div aria-hidden="true" className="outgoing">
            {out}
          </div>
        )}
        <div className="incoming">{record}</div>
      </div>
      <Pickup
        key={"arm:" + album}
        duration={duration}
        track={track}
        playing={playing}
      />
    </div>
  );
}
