// A tab's cover: a scrap of six-line tablature drawn from its title, tinted with one of the stem
// colours chosen by the artist, so the same band keeps the same colour and a list of tabs is easy
// to scan. Nothing is fetched: the covers come from the names alone.

const TINTS = ["--s-drums", "--s-bass", "--s-vocals", "--s-guitar", "--s-piano", "--s-other", "--s-guitar-rhythm", "--loop"];

/** A small, stable hash (FNV-1a) of a string. */
function hash(s: string): number {
  let h = 0x811c9dc5;
  for (let i = 0; i < s.length; i++) {
    h ^= s.charCodeAt(i);
    h = Math.imul(h, 0x01000193);
  }
  return h >>> 0;
}

/** A stream of numbers from a seed (xorshift), for the frets. */
function stream(seed: number) {
  let x = seed || 1;
  return () => {
    x ^= x << 13;
    x ^= x >>> 17;
    x ^= x << 5;
    return (x >>> 0) / 0xffffffff;
  };
}

export const tint = (artist: string) => `var(${TINTS[hash(artist.trim().toLowerCase()) % TINTS.length]})`;

/** The first letter or character of a title, skipping a leading "The". */
function initial(title: string) {
  const t = title.trim().replace(/^the\s+/i, "");
  return (Array.from(t)[0] ?? "?").toUpperCase();
}

type Props = { title: string; artist: string; size: "row" | "large" };

export function TabCover({ title, artist, size }: Props) {
  const c = tint(artist);
  const style = { ["--c" as string]: c };
  if (size === "row") {
    return (
      <span className="tab-cover row" style={style} aria-hidden="true">
        <svg viewBox="0 0 40 40">
          {[0, 1, 2, 3, 4, 5].map((i) => (
            <line key={i} x1="0" x2="40" y1={8 + i * 4.8} y2={8 + i * 4.8} />
          ))}
        </svg>
        <b>{initial(title)}</b>
      </span>
    );
  }
  // a bar or two of made-up frets: chords and single notes, so it reads as tab at a glance
  const r = stream(hash(`${title}\u0000${artist}`));
  const notes: { x: number; s: number; f: number }[] = [];
  for (let x = 22; x < 300; x += 22 + Math.floor(r() * 3) * 6) {
    const f = Math.floor(r() * 13);
    const chord = r() < 0.3;
    const s = Math.floor(r() * (chord ? 3 : 6));
    for (let k = 0; k < (chord ? 3 : 1); k++) notes.push({ x, s: s + k, f: chord ? Math.max(0, f + (k === 1 ? 2 : k === 2 ? 2 : 0)) : f });
  }
  const bar = 150 + Math.floor(r() * 3) * 6;
  return (
    <span className="tab-cover large" style={style} aria-hidden="true">
      <svg viewBox="0 0 320 120" preserveAspectRatio="xMidYMid slice">
        {[0, 1, 2, 3, 4, 5].map((i) => (
          <line key={i} className="string" x1="0" x2="320" y1={24 + i * 14} y2={24 + i * 14} />
        ))}
        <line className="barline" x1={bar} x2={bar} y1="24" y2={24 + 5 * 14} />
        {notes
          .filter((n) => Math.abs(n.x - bar) > 8)
          .map((n, i) => (
            <text key={i} x={n.x} y={24 + n.s * 14 + 4}>
              {n.f}
            </text>
          ))}
      </svg>
    </span>
  );
}
