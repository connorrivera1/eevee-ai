/**
 * The one video element in Eevee.
 *
 * The broadcast pane and every floating widget play footage through this, so
 * a clip in a mini player is literally the same player as the one in the
 * media section rather than a second implementation that drifts. That was the
 * owner's phrasing and it is also the H-D21 lesson applied to something other
 * than the ring: a component copied per surface is a component that will look
 * different per surface within a month.
 *
 * A plain `<video>` and never an embed: an embedded player refuses this app's
 * non-web origin (player error 153), while a direct stream has no such
 * restriction.
 */
export default function HudVideo({
  src,
  audible = false,
  loop = false,
  className = "hud-media-video",
  onError,
}: {
  src: string;
  /**
   * Owner-requested channels play with sound; everything Eevee puts up on
   * her own initiative stays muted, because several muted panels are a HUD
   * and several audible ones are a mess.
   */
  audible?: boolean;
  loop?: boolean;
  className?: string;
  onError?: () => void;
}) {
  return (
    <video
      className={className}
      // Keyed by URL so a new stream gets a fresh element rather than a
      // reused one that keeps the previous frame while it buffers.
      key={src}
      src={src}
      muted={!audible}
      autoPlay
      playsInline
      loop={loop}
      onError={onError}
      ref={(element) => {
        if (element === null || !audible) return;
        if (element.dataset.audioInit === "1") return;
        element.dataset.audioInit = "1";
        element.muted = false;
        element.volume = 1;
        void element.play().catch(() => {
          // Audible autoplay refused: keep the picture rather than nothing,
          // and sound arrives on the next user gesture.
          element.muted = true;
          void element.play().catch(() => undefined);
        });
      }}
    />
  );
}
