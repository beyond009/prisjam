import { useCallback, useEffect, useRef, useState } from "react";
import { api, type Status } from "./api";

export type PositionListener = (pos: number) => void;
export type SubscribePosition = (fn: PositionListener) => () => void;

/**
 * Player state for the UI. Polls the native player ~8 times a second. Smooth 60+ fps playhead
 * movement is delivered to subscribers (`onPosition`) without re-rendering the whole React tree
 * every animation frame; React `position` updates on poll / seek / pause (~8 Hz while playing,
 * 0 Hz while paused).
 */
export function useTransport(active: boolean) {
  const [status, setStatus] = useState<Status>({ position: 0, duration: 0, playing: false, counting: 0, passes: 0 });
  const [position, setPosition] = useState(0);
  const base = useRef({ position: 0, at: 0, playing: false, duration: 0, speed: 1 });
  const listeners = useRef(new Set<PositionListener>());
  /** Loop end: the playhead never glides past it between polls (the player wraps there). */
  const limit = useRef<number | null>(null);

  const emit = useCallback((p: number) => {
    for (const fn of listeners.current) fn(p);
  }, []);

  const onPosition: SubscribePosition = useCallback((fn) => {
    listeners.current.add(fn);
    return () => {
      listeners.current.delete(fn);
    };
  }, []);

  const guess = useCallback(() => {
    const b = base.current;
    if (!b.playing) return b.position;
    const p = Math.min(b.duration, b.position + ((performance.now() - b.at) / 1000) * b.speed);
    const l = limit.current;
    return l !== null && b.position <= l ? Math.min(p, l) : p;
  }, []);

  const apply = useCallback(
    (s: Status) => {
      const playing = s.playing && !s.counting;
      base.current = { position: s.position, at: performance.now(), playing, duration: s.duration, speed: base.current.speed };
      setStatus((prev) =>
        prev.playing === s.playing &&
        prev.counting === s.counting &&
        prev.passes === s.passes &&
        prev.duration === s.duration &&
        prev.position === s.position
          ? prev
          : s,
      );
      setPosition((prev) => (prev === s.position ? prev : s.position));
      if (!playing) emit(s.position);
    },
    [emit],
  );

  const refresh = useCallback(() => api.status().then(apply).catch(() => {}), [apply]);

  useEffect(() => {
    if (!active) return;
    refresh();
    const t = setInterval(refresh, 125);
    let raf = 0;
    const tick = () => {
      if (base.current.playing) emit(guess());
      raf = requestAnimationFrame(tick);
    };
    raf = requestAnimationFrame(tick);
    return () => {
      clearInterval(t);
      cancelAnimationFrame(raf);
    };
  }, [active, refresh, guess, emit]);

  const seek = useCallback(
    async (seconds: number) => {
      const d = base.current.duration;
      const s = Math.max(0, d ? Math.min(d, seconds) : seconds);
      // move the playhead now; the native player catches up within a buffer
      base.current = { ...base.current, position: s, at: performance.now() };
      setPosition(s);
      emit(s);
      await api.seek(s);
      await refresh();
    },
    [refresh, emit],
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
  const reset = useCallback(
    (duration: number) => {
      base.current = { ...base.current, position: 0, at: performance.now(), playing: false, duration };
      setStatus({ position: 0, duration, playing: false, counting: 0, passes: 0 });
      setPosition(0);
      emit(0);
    },
    [emit],
  );

  /** Playback speed, so the playhead glides at the right rate between polls. */
  const setSpeed = useCallback(
    (speed: number) => {
      const b = base.current;
      base.current = { ...b, position: guess(), at: performance.now(), speed };
    },
    [guess],
  );

  const setLimit = useCallback((end: number | null) => void (limit.current = end), []);

  return { status, position, onPosition, seek, play, pause, toggle, now, reset, setSpeed, setLimit };
}
