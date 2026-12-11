import { useCallback, useEffect, useRef, useState } from "react";
import { api, type Status } from "./api";

/**
 * Player state for the UI. Polls the native player ~8 times a second and, while playing,
 * moves the playhead every animation frame from the last poll, so it glides instead of stepping.
 */
export function useTransport(active: boolean) {
  const [status, setStatus] = useState<Status>({ position: 0, duration: 0, playing: false, counting: 0, passes: 0 });
  const [position, setPosition] = useState(0);
  const base = useRef({ position: 0, at: 0, playing: false, duration: 0, speed: 1 });
  /** Loop end: the playhead never glides past it between polls (the player wraps there). */
  const limit = useRef<number | null>(null);
  const guess = useCallback(() => {
    const b = base.current;
    if (!b.playing) return b.position;
    const p = Math.min(b.duration, b.position + ((performance.now() - b.at) / 1000) * b.speed);
    const l = limit.current;
    return l !== null && b.position <= l ? Math.min(p, l) : p;
  }, []);

  const apply = useCallback((s: Status) => {
    base.current = { position: s.position, at: performance.now(), playing: s.playing && !s.counting, duration: s.duration, speed: base.current.speed };
    setStatus(s);
    if (!s.playing) setPosition(s.position);
  }, []);

  const refresh = useCallback(() => api.status().then(apply).catch(() => {}), [apply]);

  useEffect(() => {
    if (!active) return;
    refresh();
    const t = setInterval(refresh, 125);
    let raf = 0;
    const tick = () => {
      const b = base.current;
      if (b.playing) setPosition(guess());
      raf = requestAnimationFrame(tick);
    };
    raf = requestAnimationFrame(tick);
    return () => {
      clearInterval(t);
      cancelAnimationFrame(raf);
    };
  }, [active, refresh, guess]);

  const seek = useCallback(
    async (seconds: number) => {
      const d = base.current.duration;
      const s = Math.max(0, d ? Math.min(d, seconds) : seconds);
      // move the playhead now; the native player catches up within a buffer
      base.current = { ...base.current, position: s, at: performance.now() };
      setPosition(s);
      await api.seek(s);
      await refresh();
    },
    [refresh],
  );

  const play = useCallback(async () => {
    await api.play();
    await refresh();
  }, [refresh]);

  const pause = useCallback(async () => {
    await api.pause();
    await refresh();
  }, [refresh]);

  const toggle = useCallback(() => (base.current.playing ? pause() : play()), [play, pause]);

  /** Position at this instant, for callers outside the render cycle (saving, shortcuts). */
  const now = guess;

  /** For a freshly loaded song: forget the old one's state. */
  const reset = useCallback((duration: number) => {
    base.current = { ...base.current, position: 0, at: performance.now(), playing: false, duration };
    setStatus({ position: 0, duration, playing: false, counting: 0, passes: 0 });
    setPosition(0);
  }, []);

  /** Playback speed, so the playhead glides at the right rate between polls. */
  const setSpeed = useCallback((speed: number) => {
    const b = base.current;
    base.current = { ...b, position: guess(), at: performance.now(), speed };
  }, [guess]);

  const setLimit = useCallback((end: number | null) => void (limit.current = end), []);

  return { status, position, seek, play, pause, toggle, now, reset, setSpeed, setLimit };
}
