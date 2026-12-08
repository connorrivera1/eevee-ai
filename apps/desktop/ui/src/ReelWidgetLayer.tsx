import {
  FormEvent,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import type { CSSProperties } from "react";
import {
  NOTHING_YET,
  readMediaResponse,
  transportEnabled,
  type MusicAction,
  type MusicReading,
} from "./musicModel";
import { buildTranscript } from "./transcriptModel";
import { REEL_WIDGET_MOTION } from "./reelMotionContract";
import type { MissionControlSnapshot } from "./types";
import "./reelWidgetLayer.css";

interface ReelWidgetLayerProps {
  chatOpen: boolean;
  musicOpen: boolean;
  snapshot: MissionControlSnapshot | null;
  liveReply?: string | null;
  /** A tool round is underway: no draft streams, so the log shows a quiet ellipsis. */
  composing?: boolean;
  active?: boolean;
  onCloseChat: () => void;
  onCloseMusic: () => void;
  onSend: (text: string) => Promise<boolean>;
  onStop: () => void;
  invokeMusic?: (action: MusicAction) => Promise<unknown>;
}

const bridgeMusic = async (action: MusicAction): Promise<unknown> => {
  const bridge = window.__TAURI__;
  if (!bridge) {
    return {
      refused: true,
      code: "no_bridge",
      message: "The music is only reachable from the Eevee app.",
    };
  }
  return bridge.core.invoke("media_control_request", { action });
};

function splitTrack(reading: MusicReading): { title: string; artist: string } {
  const structuredTitle = reading.title?.trim();
  const structuredArtist = reading.artist?.trim();
  if (structuredTitle) {
    return {
      title: structuredTitle,
      artist: structuredArtist ?? reading.player ?? "Unknown artist",
    };
  }
  const track = reading.track?.trim();
  if (!track) {
    return {
      title: "NO TRACK",
      artist: reading.absence ?? reading.player ?? "Nothing is open",
    };
  }
  const marker = track.lastIndexOf(" by ");
  if (marker < 1) {
    return { title: track, artist: reading.player ?? "Unknown artist" };
  }
  return {
    title: track.slice(0, marker),
    artist: track.slice(marker + 4),
  };
}

function formatTime(seconds: number | null): string {
  if (seconds === null || !Number.isFinite(seconds) || seconds < 0) return "--:--";
  const whole = Math.floor(seconds);
  const hours = Math.floor(whole / 3600);
  const minutes = Math.floor((whole % 3600) / 60);
  const remainder = whole % 60;
  return hours > 0
    ? `${hours}:${minutes.toString().padStart(2, "0")}:${remainder.toString().padStart(2, "0")}`
    : `${minutes}:${remainder.toString().padStart(2, "0")}`;
}

function widgetMotionStyle(enterDelayMs: number): CSSProperties {
  return {
    "--reel-widget-enter-ms": `${REEL_WIDGET_MOTION.enterMs}ms`,
    "--reel-widget-enter-delay": `${enterDelayMs}ms`,
    "--reel-widget-close-ms": `${REEL_WIDGET_MOTION.closeMs}ms`,
  } as CSSProperties;
}

function useWidgetPresence(open: boolean, exitMs = REEL_WIDGET_MOTION.closeMs) {
  const [retained, setRetained] = useState(open);
  useEffect(() => {
    if (open) {
      // `open` makes the widget visible synchronously. Retaining it is state
      // for the later exit animation, so it can settle on the next task
      // without a synchronous state write inside the effect.
      const timer = window.setTimeout(() => setRetained(true), 0);
      return () => window.clearTimeout(timer);
    }
    if (!retained) return undefined;
    const timer = window.setTimeout(() => setRetained(false), exitMs);
    return () => window.clearTimeout(timer);
  }, [exitMs, open, retained]);
  return {
    mounted: open || retained,
    closing: !open && retained,
  };
}

function PlaybackIcon({ name }: { name: "previous" | "play" | "pause" | "next" | "repeat" }) {
  return (
    <svg viewBox="0 0 20 20" aria-hidden="true">
      {name === "previous" && <><path d="M5 4v12" /><path d="m15 5-8 5 8 5Z" /></>}
      {name === "play" && <path d="m7 4 9 6-9 6Z" />}
      {name === "pause" && <><path d="M7 5v10" /><path d="M13 5v10" /></>}
      {name === "next" && <><path d="M15 4v12" /><path d="m5 5 8 5-8 5Z" /></>}
      {name === "repeat" && <><path d="M5 6h8.5l-2-2" /><path d="m13.5 6-2 2" /><path d="M15 14H6.5l2 2" /><path d="m6.5 14 2-2" /></>}
    </svg>
  );
}

function ChatWidget({
  snapshot,
  liveReply,
  composing,
  active,
  onClose,
  onSend,
  onStop,
  closing,
}: {
  snapshot: MissionControlSnapshot | null;
  liveReply?: string | null;
  composing: boolean;
  active: boolean;
  onClose: () => void;
  onSend: (text: string) => Promise<boolean>;
  onStop: () => void;
  closing: boolean;
}) {
  const [draft, setDraft] = useState("");
  const [sending, setSending] = useState(false);
  const logRef = useRef<HTMLDivElement | null>(null);
  const lines = useMemo(() => buildTranscript(snapshot), [snapshot]);

  useEffect(() => {
    const log = logRef.current;
    if (log) log.scrollTop = log.scrollHeight;
  }, [lines, liveReply, composing]);

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    const text = draft.trim();
    if (!text || sending) return;
    setDraft("");
    setSending(true);
    const sent = await onSend(text);
    setSending(false);
    if (!sent) setDraft(text);
  };

  return (
    <section
      className={`reel-widget reel-chat-widget${closing ? " is-closing" : ""}`}
      style={widgetMotionStyle(REEL_WIDGET_MOTION.chatEnterDelayMs)}
      aria-label="Chat widget"
    >
      <header className="reel-widget-tab">
        <span>EEVEE_STD_F8444H</span>
        <button type="button" onClick={onClose} aria-label="Close chat widget" />
      </header>
      <div
        className="reel-chat-log"
        ref={logRef}
        role="log"
        tabIndex={0}
        aria-live="polite"
      >
        {lines.length === 0 && !liveReply && (
          <p className="is-eevee">► Standing by.</p>
        )}
        {lines.map((line) => (
          <p key={line.id} className={line.owner ? "is-owner" : "is-eevee"}>
            {line.owner ? "$" : "►"} {line.text}
          </p>
        ))}
        {liveReply && <p className="is-eevee is-live">► {liveReply}</p>}
        {composing && !liveReply && (
          <p className="is-eevee is-live is-composing" aria-label="Eevee is composing a reply">
            ► …
          </p>
        )}
      </div>
      <div className={`reel-chat-progress${active || sending ? " is-active" : ""}`} aria-hidden="true">
        <span />
      </div>
      <form className="reel-chat-form" onSubmit={(event) => void submit(event)}>
        <label className="sr-only" htmlFor="reel-chat-command">Enter message</label>
        <span aria-hidden="true">&gt;</span>
        <input
          id="reel-chat-command"
          value={draft}
          onChange={(event) => setDraft(event.target.value)}
          placeholder="enter message..."
          autoComplete="off"
          spellCheck="false"
        />
        <div className="reel-chat-actions">
          <button
            type="button"
            className="reel-chat-image"
            disabled
            title="Image attachment transport is not connected yet"
          >
            [+ img]
          </button>
          {(active || sending) && (
            <button type="button" className="reel-chat-stop" onClick={onStop}>
              [stop]
            </button>
          )}
          <button type="submit" disabled={sending || draft.trim() === ""}>
            [send ↵]
          </button>
        </div>
      </form>
    </section>
  );
}

function MusicWidget({
  onClose,
  invoke,
  closing,
}: {
  onClose: () => void;
  invoke: (action: MusicAction) => Promise<unknown>;
  closing: boolean;
}) {
  const [reading, setReading] = useState<MusicReading>(NOTHING_YET);
  const [busy, setBusy] = useState(false);
  const [displayPosition, setDisplayPosition] = useState<number | null>(null);
  const alive = useRef(true);

  useEffect(() => {
    alive.current = true;
    return () => {
      alive.current = false;
    };
  }, []);

  const send = useCallback(async (action: MusicAction) => {
    setBusy(true);
    try {
      const response = await invoke(action);
      if (alive.current) setReading(readMediaResponse(response));
    } catch {
      if (alive.current) setReading(readMediaResponse(null));
    } finally {
      if (alive.current) setBusy(false);
    }
  }, [invoke]);

  useEffect(() => {
    const refresh = async () => {
      try {
        const response = await invoke("now_playing");
        if (alive.current) setReading(readMediaResponse(response));
      } catch {
        if (alive.current) {
          setReading(readMediaResponse(null));
        }
      }
    };
    void refresh();
    const poll = window.setInterval(() => void refresh(), 5_000);
    return () => window.clearInterval(poll);
  }, [invoke]);

  useEffect(() => {
    setDisplayPosition(reading.positionSeconds);
  }, [reading.positionSeconds]);

  const hasDisplayPosition = displayPosition !== null;
  useEffect(() => {
    if (!reading.playing || !hasDisplayPosition) return;
    const tick = window.setInterval(() => {
      setDisplayPosition((current) => {
        if (current === null) return null;
        return reading.durationSeconds === null
          ? current + 1
          : Math.min(current + 1, reading.durationSeconds);
      });
    }, 1_000);
    return () => window.clearInterval(tick);
  }, [hasDisplayPosition, reading.durationSeconds, reading.playing]);

  const track = splitTrack(reading);
  const enabled = transportEnabled(reading, busy);
  const duration = reading.durationSeconds;
  const position = displayPosition === null
    ? reading.positionSeconds
    : duration === null
      ? displayPosition
      : Math.min(displayPosition, duration);
  const progress = duration !== null && duration > 0 && position !== null
    ? Math.min(100, Math.max(0, (position / duration) * 100))
    : 0;
  const repeatActive = reading.repeatState !== null && reading.repeatState !== "off";

  return (
    <section
      className={`reel-widget reel-music-widget${closing ? " is-closing" : ""}`}
      style={widgetMotionStyle(REEL_WIDGET_MOTION.musicEnterDelayMs)}
      aria-label="Spotify widget"
    >
      <header className="reel-widget-tab">
        <span>{(reading.player ?? "SPOTIFY").toUpperCase()}_JSON</span>
        <button type="button" onClick={onClose} aria-label="Close music widget" />
      </header>
      <div className={`reel-music-art${reading.artworkUrl ? " has-artwork" : ""}`} aria-hidden="true">
        {reading.artworkUrl && <img src={reading.artworkUrl} alt="" />}
        <span className="reel-music-silhouette" />
        <strong>IDLE</strong>
      </div>
      <div className="reel-music-copy">
        <strong className="reel-music-title">{track.title}</strong>
        <span className="reel-music-artist">{track.artist}</span>
        <div className="reel-music-time">
          <span>{formatTime(position)}</span>
          <i><b style={{ width: `${progress}%` }} /></i>
          <span>{formatTime(duration)}</span>
        </div>
        <div className="reel-music-controls" role="group" aria-label="Playback">
          <button type="button" disabled={!enabled} onClick={() => void send("previous")} aria-label="Previous track"><PlaybackIcon name="previous" /></button>
          <button type="button" className="is-primary" disabled={!enabled} onClick={() => void send("playpause")} aria-label={reading.playing ? "Pause" : "Play"}><PlaybackIcon name={reading.playing ? "pause" : "play"} /></button>
          <button type="button" disabled={!enabled} onClick={() => void send("next")} aria-label="Next track"><PlaybackIcon name="next" /></button>
          <button
            type="button"
            className={repeatActive ? "is-active" : undefined}
            disabled={!enabled}
            onClick={() => void send("repeat")}
            aria-label="Toggle repeat"
            aria-pressed={repeatActive}
          ><PlaybackIcon name="repeat" /></button>
        </div>
      </div>
    </section>
  );
}

export default function ReelWidgetLayer({
  chatOpen,
  musicOpen,
  snapshot,
  liveReply,
  composing = false,
  active = false,
  onCloseChat,
  onCloseMusic,
  onSend,
  onStop,
  invokeMusic = bridgeMusic,
}: ReelWidgetLayerProps) {
  const chat = useWidgetPresence(chatOpen);
  const music = useWidgetPresence(musicOpen);
  if (!chat.mounted && !music.mounted) return null;
  return (
    <div className="reel-widget-layer" aria-label="Eevee widgets">
      {chat.mounted && (
        <ChatWidget
          snapshot={snapshot}
          liveReply={liveReply}
          composing={composing}
          active={active}
          onClose={onCloseChat}
          onSend={onSend}
          onStop={onStop}
          closing={chat.closing}
        />
      )}
      {music.mounted && (
        <MusicWidget
          onClose={onCloseMusic}
          invoke={invokeMusic}
          closing={music.closing}
        />
      )}
    </div>
  );
}
