// Names for a score's tracks. Many tabs leave them as "Track 1", "Track 2"…; those are named from
// what the track is: guitar or bass, its sound when the file gives a guitar one, and how it is
// played (mostly chords: rhythm; mostly single notes up high: lead; single notes across many
// strings: arpeggios). Names that come out the same are numbered.
import { t } from "./i18n";
import type { ScoreTrack } from "./score";

/** "Track 3", "Untitled", "" and the like: names that say nothing. */
export const isGeneric = (name: string) =>
  !name.trim() || /^(track|untitled|piste|spur|pista|traccia|трек|音轨|轨道)\s*\d*$/i.test(name.trim());

function described(tr: ScoreTrack): string {
  if (tr.instrument === "drums") return t("Drums");
  if (tr.instrument === "bass") return t("Bass");
  const p = tr.program;
  if (p === 24 || p === 25) return t("Acoustic guitar");
  if (p === 29 || p === 30) return t("Distorted guitar");
  let beats = 0;
  let chords = 0;
  let pitch = 0;
  let notes = 0;
  let spread = 0; // strings used per bar, over bars with notes
  let barsWith = 0;
  for (const bar of tr.bars) {
    const used = new Set<number>();
    for (const b of bar.beats) {
      const ns = (b.notes ?? []).filter((n) => !n.tie && !n.dead);
      if (!ns.length) continue;
      beats++;
      if (ns.length >= 2) chords++;
      for (const n of ns) {
        pitch += (tr.strings[n.string - 1] ?? 40) + n.fret;
        notes++;
        used.add(n.string);
      }
    }
    if (used.size) {
      spread += used.size;
      barsWith++;
    }
  }
  if (!beats) return t("Guitar");
  const chordy = chords / beats;
  const high = pitch / Math.max(1, notes);
  if (chordy > 0.4) return t("Rhythm guitar");
  if (chordy < 0.15 && high >= 62) return t("Lead guitar");
  // single notes walking across the strings: chords picked apart
  if (spread / Math.max(1, barsWith) >= 4) return t("Arpeggio guitar");
  return t("Guitar");
}

/** A name for each track: its own when it has one, else one worked out from its notes. */
export function partNames(tracks: ScoreTrack[]): string[] {
  const names = tracks.map((tr) => (isGeneric(tr.name) ? described(tr) : tr.name.trim()));
  const count = new Map<string, number>();
  names.forEach((n, i) => isGeneric(tracks[i].name) && count.set(n, (count.get(n) ?? 0) + 1));
  const seen = new Map<string, number>();
  return names.map((n, i) => {
    if (!isGeneric(tracks[i].name) || (count.get(n) ?? 0) < 2) return n;
    const k = (seen.get(n) ?? 0) + 1;
    seen.set(n, k);
    return `${n} ${k}`;
  });
}
